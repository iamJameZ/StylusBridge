package com.stylusbridge

import android.content.Context
import android.hardware.usb.UsbAccessory
import android.hardware.usb.UsbManager
import android.os.ParcelFileDescriptor
import android.util.Log
import android.view.View
import java.io.FileDescriptor
import java.io.FileOutputStream

object UsbStreamService {

    private const val TAG = "StylusBridgeUsbService"
    private var fileDescriptor: ParcelFileDescriptor? = null
    private var workerThread: Thread? = null
    private var watcherThread: Thread? = null
    private var transport: NativeTransport? = null

    // Native zero-allocation packet ring
    private val queue = NativeQueue()

    @Volatile private var isStreamOpen = false
    private var currentListener: TouchListener? = null

    private const val HEARTBEAT_PACKET_SIZE = 22

    fun updateView(view: View) {
        if (currentListener != null) {
            view.setOnTouchListener(currentListener)
            view.setOnGenericMotionListener(currentListener)
            view.requestFocus()
        }
    }

    /**
     * BLOCKING call to open the stream.
     * Call this from a background thread (Dispatchers.IO).
     */
    fun connect(usbManager: UsbManager, accessory: UsbAccessory, context: Context): Boolean {
        if (isStreamOpen) {
            closeStream()
        }

        return try {
            val pfd = usbManager.openAccessory(accessory)

            if (pfd == null) {
                Log.e(TAG, "OS refused to open accessory. PC app likely not running.")
                return false
            }
            fileDescriptor = pfd

            // Read preference once at connection time — not per-event
            val stylusOnly = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
                .getBoolean("stylus_only", false)
            currentListener = TouchListener(queue.sink, stylusOnly)
            queue.clear()

            if (NativeCore.nativeAvailable) {
                val fd = pfd.detachFd()
                fileDescriptor = null
                val handle = NativeCore.transportStartFd(queue.handle, fd, 0)
                if (handle == 0L) {
                    Log.e(TAG, "Failed to start native USB transport")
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
                    name = "StylusBridge-UsbWatcher"
                    isDaemon = true
                    start()
                }
            } else {
                val fd: FileDescriptor = pfd.fileDescriptor
                val rawOutputStream = FileOutputStream(fd)
                isStreamOpen = true
                workerThread = Thread {
                    writeLoop(rawOutputStream)
                }.apply {
                    name = "StylusBridge-UsbWriter"
                    start()
                }
            }

            Log.d(TAG, "USB Stream Opened Successfully")
            true

        } catch (e: Exception) {
            Log.e(TAG, "Error in connect()", e)
            closeStream()
            false
        }
    }

    private fun writeLoop(stream: FileOutputStream) {
        val heartbeat = ByteArray(HEARTBEAT_PACKET_SIZE) { 127.toByte() }

        while (isStreamOpen) {
            try {
                // Waits up to 100ms for data, drains it instantly if available.
                // The heartbeat tells the desktop that a motionless pen is still there.
                val hasData = queue.drain(stream, 100)

                if (!hasData) {
                    stream.write(heartbeat)
                }
            } catch (e: Exception) {
                Log.e(TAG, "Write Loop Error: ${e.message}")
                isStreamOpen = false
                break
            }
        }

        try { stream.close() } catch (e: Exception) {}
    }

    fun closeStream() {
        Log.d(TAG, "Closing Stream...")
        isStreamOpen = false

        val native = transport
        transport = null
        native?.close()

        try {
            workerThread?.interrupt()
            workerThread?.join(1000)
        } catch (e: Exception) {}
        workerThread = null

        val watcher = watcherThread
        watcherThread = null
        if (watcher != null && watcher !== Thread.currentThread()) {
            try { watcher.join(1000) } catch (_: Exception) {}
        }

        currentListener = null

        try {
            fileDescriptor?.close()
        } catch (e: Exception) {}
        fileDescriptor = null
        queue.clear()
        Log.d(TAG, "Stream Closed.")
    }
}
