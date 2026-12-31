package com.stylusbridge

import android.os.ParcelFileDescriptor
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import kotlin.concurrent.thread

/**
 * Waits for the desktop app to connect and streams pen packets to it.
 *
 * Keeps listening while connected: a PC that lost its link simply connects
 * again and replaces the old session. Callbacks run on background threads.
 */
class WifiPenServer(
    private val password: String,
    private val onConnected: () -> Unit,
    private val onDisconnected: () -> Unit,
    private val linkTimeoutMs: Int = 5000,
) {
    private val serverSocket = ServerSocket()
    @Volatile private var session: Session? = null
    @Volatile private var closed = false

    /** Stable sink that forwards to whichever PC is currently connected. */
    val sink: PacketSink = object : PacketSink {
        override fun onSamples(width: Float, height: Float, samples: FloatArray, count: Int) {
            session?.sink?.onSamples(width, height, samples, count)
        }
        override fun writePacket(toolType: Int, action: Int, x: Int, y: Int) {
            session?.sink?.writePacket(toolType, action, x, y)
        }
    }

    val port: Int get() = serverSocket.localPort

    /**
     * Throws IOException if the address is not available (yet). [beforeAccept]
     * runs once the port is open but before any PC can be let in.
     */
    fun start(address: InetAddress, port: Int, beforeAccept: () -> Unit = {}) {
        serverSocket.reuseAddress = true
        serverSocket.bind(InetSocketAddress(address, port))
        beforeAccept()
        thread(name = "StylusBridge-WifiAccept", isDaemon = true) { acceptLoop() }
    }

    /** Queues one packet for the connected PC, if any. Never blocks. */
    fun send(data: ByteArray, offset: Int, length: Int) {
        session?.send(data, offset, length)
    }

    fun close() {
        closed = true
        try { serverSocket.close() } catch (_: IOException) {}
        val last = synchronized(this) { session.also { session = null } }
        last?.close()
    }

    private fun acceptLoop() {
        while (!closed) {
            val socket = try { serverSocket.accept() } catch (_: IOException) { break }
            val accepted = try {
                socket.tcpNoDelay = true
                socket.trafficClass = 0xB8 // "Expedited": ahead of downloads on a busy Wi-Fi
                socket.soTimeout = HANDSHAKE_TIMEOUT_MS
                WifiHandshake.serve(socket.getInputStream(), socket.getOutputStream(), password)
            } catch (_: IOException) {
                false
            }
            if (accepted) {
                startSession(socket)
            } else {
                try { socket.close() } catch (_: IOException) {}
                if (!closed) Thread.sleep(REFUSED_DELAY_MS) // Slows down password guessing
            }
        }
    }

    private fun startSession(socket: Socket) {
        val next = Session(socket)
        val previous = synchronized(this) {
            if (closed) {
                next.close()
                return
            }
            session.also { session = next }
        }
        previous?.close()
        onConnected()
        next.start()
    }

    private fun sessionEnded(ended: Session) {
        ended.close()
        synchronized(this) {
            if (session !== ended) return // Replaced, closed or already reported
            session = null
        }
        onDisconnected()
    }

    private inner class Session(private val socket: Socket) {
        val queue = NativeQueue()
        val sink: PacketSink get() = queue.sink
        private val closed = java.util.concurrent.atomic.AtomicBoolean(false)
        @Volatile private var transport: NativeTransport? = null

        fun send(data: ByteArray, offset: Int, length: Int) {
            NativeCore.writeBytes(queue.handle, data, offset, length)
        }

        fun start() {
            if (NativeCore.nativeAvailable) {
                val fd = duplicateSocketFd(socket)
                val handle = if (fd >= 0) {
                    NativeCore.transportStartFd(queue.handle, fd, linkTimeoutMs.toLong())
                } else 0L
                if (handle == 0L) {
                    sessionEnded(this)
                    return
                }
                val native = NativeTransport(handle)
                transport = native
                thread(name = "StylusBridge-WifiWatcher", isDaemon = true) {
                    while (!closed.get()) {
                        if (native.awaitClosed(500)) {
                            if (!closed.get()) sessionEnded(this)
                            break
                        }
                    }
                }
                return
            }
            thread(name = "StylusBridge-WifiWriter", isDaemon = true, priority = Thread.MAX_PRIORITY) { writeLoop() }
            thread(name = "StylusBridge-WifiReader", isDaemon = true) { readLoop() }
        }

        private fun duplicateSocketFd(socket: Socket): Int {
            var pfd: ParcelFileDescriptor? = null
            return try {
                pfd = ParcelFileDescriptor.fromSocket(socket) ?: return -1
                val dup = ParcelFileDescriptor.dup(pfd.fileDescriptor)
                try {
                    dup.detachFd()
                } finally {
                    try { dup.close() } catch (_: IOException) {}
                }
            } catch (e: IOException) {
                -1
            } finally {
                // The original fd belongs to the Socket; detach the PFD wrapper
                // first so only Socket.close() closes it (the dup stays open).
                try { pfd?.detachFd() } catch (_: IOException) {}
                try { socket.close() } catch (_: IOException) {}
            }
        }

        fun close() {
            if (!closed.compareAndSet(false, true)) return
            val native = transport
            transport = null
            try { socket.close() } catch (_: IOException) {}
            native?.close()
            NativeCore.destroy(queue.handle)
        }

        private fun writeLoop() {
            val heartbeat = ByteArray(22) { 127 }
            try {
                val stream = socket.getOutputStream()
                while (!socket.isClosed) {
                    if (!queue.drain(stream, 100)) stream.write(heartbeat)
                }
            } catch (_: IOException) {
                // Link gone; reported below
            }
            sessionEnded(this)
        }

        /** The PC only sends keep-alives. Silence means the link is dead. */
        private fun readLoop() {
            try {
                socket.soTimeout = linkTimeoutMs
                val stream = socket.getInputStream()
                val sink = ByteArray(64)
                while (stream.read(sink) >= 0) { /* still there */ }
            } catch (_: IOException) {
                // Timed out or closed; reported below
            }
            sessionEnded(this)
        }
    }

    private companion object {
        const val HANDSHAKE_TIMEOUT_MS = 5000
        const val REFUSED_DELAY_MS = 1000L
    }
}
