package com.stylusbridge

import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * JNI bridge to `stylusbridge-core/src/android.rs`.
 *
 * The native side computes tilt angles, scales coordinates, packs 22-byte
 * `PenPacket`s and owns the drop-oldest-move packet ring. One JNI transition
 * per `MotionEvent` (batched historical samples), zero allocations on the
 * sample path, no JVM monitor contention between the UI and writer threads.
 *
 * On the host JVM (unit tests without the NDK library), a Kotlin
 * [PacketRingBuffer] fallback provides identical behavior so tests run without
 * loading a native `.so`.
 */
object NativeCore {
    private val loaded: Boolean = try {
        System.loadLibrary("stylusbridge_core")
        true
    } catch (_: UnsatisfiedLinkError) {
        false
    }

    val nativeAvailable: Boolean get() = loaded

    private class FallbackState {
        val ring = PacketRingBuffer(PacketRingBuffer.DEFAULT_CAPACITY)
        val sink: PacketSink

        init {
            sink = OutputStreamPacketSink(object : OutputStream() {
                override fun write(b: ByteArray, off: Int, len: Int) = ring.write(b, off, len)
                override fun write(b: Int) { /* unused */ }
            })
        }
    }

    private val fallbackQueues = ConcurrentHashMap<Long, FallbackState>()
    private val nextHandle = AtomicLong(1)

    fun create(): Long =
        if (loaded) nativeCreate()
        else {
            val h = nextHandle.getAndIncrement()
            fallbackQueues[h] = FallbackState()
            h
        }

    fun destroy(handle: Long) {
        if (loaded) nativeDestroy(handle) else fallbackQueues.remove(handle)
    }

    /** Interleaved samples: [toolType, action, x, y, pressure, tiltRad, orientationRad] × count. */
    fun onMotionEvent(handle: Long, width: Float, height: Float, samples: FloatArray, count: Int) {
        if (loaded) {
            nativeOnMotionEvent(handle, width, height, samples, count)
            return
        }
        fallbackQueues[handle]?.sink?.onSamples(width, height, samples, count)
    }

    fun writePacket(handle: Long, toolType: Int, action: Int, x: Int, y: Int) {
        if (loaded) {
            nativeWritePacket(handle, toolType, action, x, y)
            return
        }
        val state = fallbackQueues[handle] ?: return
        val buf = ByteBuffer.allocate(22).order(ByteOrder.LITTLE_ENDIAN)
        buf.put(toolType.toByte()).put(action.toByte()).putInt(x).putInt(y)
        buf.putInt(0).putInt(0).putInt(0)
        state.ring.write(buf.array(), 0, 22)
    }

    fun writeBytes(handle: Long, data: ByteArray, off: Int, len: Int): Boolean {
        if (loaded) return nativeWriteBytes(handle, data, off, len)
        val state = fallbackQueues[handle] ?: return false
        state.ring.write(data, off, len)
        return true
    }

    /** Waits up to [timeoutMs] for packets, filling [dst]; returns bytes written. */
    fun drain(handle: Long, dst: ByteArray, timeoutMs: Long): Int {
        if (loaded) return nativeDrain(handle, dst, timeoutMs)
        val state = fallbackQueues[handle] ?: return 0
        var bytes = 0
        val ok = state.ring.waitForDataAndDrain(object : OutputStream() {
            override fun write(b: ByteArray, off: Int, len: Int) {
                bytes = minOf(len, dst.size)
                System.arraycopy(b, off, dst, 0, bytes)
            }
            override fun write(b: Int) { /* unused */ }
        }, timeoutMs)
        return if (ok) bytes else 0
    }

    fun isEmpty(handle: Long): Boolean =
        if (loaded) nativeIsEmpty(handle) else fallbackQueues[handle]?.ring?.isEmpty() ?: true

    fun clear(handle: Long) {
        if (loaded) nativeClear(handle) else fallbackQueues[handle]?.ring?.clear()
    }

    fun transportStartFd(ringHandle: Long, fd: Int, linkTimeoutMs: Long): Long =
        if (loaded) nativeTransportStartFd(ringHandle, fd, linkTimeoutMs) else 0

    fun transportStartStream(ringHandle: Long, stream: OutputStream): Long =
        if (loaded) nativeTransportStartStream(ringHandle, stream) else 0

    fun transportWaitClosed(handle: Long, timeoutMs: Long): Boolean =
        if (!loaded || handle == 0L) true else nativeTransportWaitClosed(handle, timeoutMs)

    fun transportStop(handle: Long) {
        if (loaded) nativeTransportStop(handle)
    }

    fun transportDestroy(handle: Long) {
        if (loaded) nativeTransportDestroy(handle)
    }

    // --- JNI declarations (resolved from libstylusbridge_core.so) ---
    private external fun nativeCreate(): Long
    private external fun nativeDestroy(handle: Long)
    private external fun nativeOnMotionEvent(handle: Long, width: Float, height: Float, samples: FloatArray, count: Int)
    private external fun nativeWritePacket(handle: Long, toolType: Int, action: Int, x: Int, y: Int)
    private external fun nativeWriteBytes(handle: Long, data: ByteArray, off: Int, len: Int): Boolean
    private external fun nativeDrain(handle: Long, dst: ByteArray, timeoutMs: Long): Int
    private external fun nativeIsEmpty(handle: Long): Boolean
    private external fun nativeClear(handle: Long)
    private external fun nativeTransportStartFd(ringHandle: Long, fd: Int, linkTimeoutMs: Long): Long
    private external fun nativeTransportStartStream(ringHandle: Long, stream: OutputStream): Long
    private external fun nativeTransportWaitClosed(handle: Long, timeoutMs: Long): Boolean
    private external fun nativeTransportStop(handle: Long)
    private external fun nativeTransportDestroy(handle: Long)
}
