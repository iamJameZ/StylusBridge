package com.stylusbridge

import java.io.OutputStream

/**
 * Owns a native packet ring and provides the writer-side drain used by USB,
 * Bluetooth and Wi-Fi services. No Kotlin lock, no per-packet allocation.
 */
class NativeQueue {
    val handle: Long = NativeCore.create()
    val sink: PacketSink = NativePacketSink(handle)
    private val scratch = ByteArray(256 * 22)

    /** Drains queued packets into [stream] with no lock held during I/O.
     *  Returns false if nothing arrived within [timeoutMs]. */
    fun drain(stream: OutputStream, timeoutMs: Long = 100): Boolean {
        val n = NativeCore.drain(handle, scratch, timeoutMs)
        if (n <= 0) return false
        stream.write(scratch, 0, n)
        return true
    }

    fun clear() = NativeCore.clear(handle)
}
