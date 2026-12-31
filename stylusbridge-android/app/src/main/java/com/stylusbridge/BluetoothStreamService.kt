package com.stylusbridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothSocket
import android.content.Context
import android.util.Log
import android.view.View
import java.io.BufferedOutputStream
import java.io.IOException
import java.io.OutputStream
import java.util.UUID

object BluetoothStreamService {

    private const val TAG = "StylusBridgeBtService"
    private const val DEBUG = false
    private val SPP_UUID: UUID = UUID.fromString("00001101-0000-1000-8000-00805F9B34FB")
    private const val PACKET_SIZE = 22
    private val HEARTBEAT = ByteArray(PACKET_SIZE) { 127.toByte() }
    private const val OUTPUT_BUFFER_SIZE = PACKET_SIZE * 16

    private var socket: BluetoothSocket? = null
    private var workerThread: Thread? = null
    private var watcherThread: Thread? = null
    private var transport: NativeTransport? = null

    // Native zero-allocation packet ring
    private val queue = NativeQueue()

    @Volatile private var isStreamOpen = false
    private var currentListener: TouchListener? = null

    fun updateView(view: View) {
        currentListener?.let {
            view.setOnTouchListener(it)
            view.setOnGenericMotionListener(it)
            view.requestFocus()
        }
    }

    @SuppressLint("MissingPermission")
    fun connect(device: BluetoothDevice, context: Context): Boolean {
        if (isStreamOpen) closeStream()

        Log.d(TAG, "Connecting to ${device.name} (${device.address})")

        val btSocket = openSocket(device) ?: return false

        return try {
            btSocket.connect()
            val stylusOnly = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
                .getBoolean("stylus_only", false)
            currentListener = TouchListener(queue.sink, stylusOnly)
            queue.clear()
            socket = btSocket

            if (NativeCore.nativeAvailable) {
                val handle = NativeCore.transportStartStream(queue.handle, btSocket.outputStream)
                if (handle == 0L) {
                    Log.e(TAG, "Failed to start native Bluetooth transport")
                    try { btSocket.close() } catch (_: Exception) {}
                    socket = null
                    currentListener = null
                    return false
                }
                val native = NativeTransport(handle)
                transport = native
                isStreamOpen = true
                watcherThread = Thread {
                    while (isStreamOpen) {
                        if (native.awaitClosed(500)) {
                            if (isStreamOpen) closeStream()
                            break
                        }
                    }
                }.apply {
                    name = "StylusBridge-BtWatcher"
                    isDaemon = true
                    start()
                }
            } else {
                val bufferedStream = BufferedOutputStream(btSocket.outputStream, OUTPUT_BUFFER_SIZE)
                isStreamOpen = true
                workerThread = Thread {
                    writeLoop(bufferedStream)
                }.apply {
                    name = "StylusBridge-BtWriter"
                    priority = Thread.MAX_PRIORITY
                    start()
                }
            }

            Log.d(TAG, "Bluetooth stream opened successfully")
            true

        } catch (e: IOException) {
            Log.e(TAG, "RFCOMM connect() failed: ${e.message}")
            try { btSocket.close() } catch (_: Exception) {}
            socket = null
            currentListener = null
            false
        }
    }

    fun closeStream() {
        Log.d(TAG, "Closing Bluetooth stream...")
        isStreamOpen = false

        val native = transport
        transport = null
        if (native != null) {
            // Closing the Java socket unblocks any in-flight write in the
            // native thread; then stop/join the native transport.
            try { socket?.close() } catch (_: Exception) {}
            native.close()
        } else {
            try {
                workerThread?.interrupt()
                workerThread?.join(1000)
            } catch (_: Exception) {}
            try { socket?.close() } catch (_: Exception) {}
        }

        workerThread = null
        socket = null

        val watcher = watcherThread
        watcherThread = null
        if (watcher != null && watcher !== Thread.currentThread()) {
            try { watcher.join(1000) } catch (_: Exception) {}
        }

        currentListener = null
        queue.clear()

        Log.d(TAG, "Bluetooth stream closed.")
    }

    @SuppressLint("MissingPermission")
    fun getPairedDevices(adapter: BluetoothAdapter): List<BluetoothDevice> =
        adapter.bondedDevices.toList()

    @SuppressLint("MissingPermission")
    fun startDiscovery(adapter: BluetoothAdapter) {
        if (adapter.isDiscovering) adapter.cancelDiscovery()
        adapter.startDiscovery()
    }

    @SuppressLint("MissingPermission")
    fun cancelDiscovery(adapter: BluetoothAdapter) {
        if (adapter.isDiscovering) adapter.cancelDiscovery()
    }

    @SuppressLint("MissingPermission")
    private fun openSocket(device: BluetoothDevice): BluetoothSocket? {
        return try {
            device.createRfcommSocketToServiceRecord(SPP_UUID)
        } catch (e: IOException) {
            Log.w(TAG, "Secure socket failed, falling back to insecure: ${e.message}")
            try {
                device.createInsecureRfcommSocketToServiceRecord(SPP_UUID)
            } catch (e2: IOException) {
                Log.e(TAG, "Insecure socket also failed: ${e2.message}")
                null
            }
        }
    }

    private fun writeLoop(stream: BufferedOutputStream) {
        while (isStreamOpen) {
            try {
                // Waits up to 100ms for data, drains it instantly if available
                val hasData = queue.drain(stream, 100)

                if (!hasData) {
                    stream.write(HEARTBEAT)
                }

                // CRUCIAL: Must flush the BufferedOutputStream to send over Bluetooth
                stream.flush()

            } catch (e: Exception) {
                Log.e(TAG, "Bluetooth write loop error: ${e.message}")
                isStreamOpen = false
                break
            }
        }

        try { stream.close() } catch (_: Exception) {}
    }
}
