package com.stylusbridge

import java.util.concurrent.atomic.AtomicBoolean

/** Owns a Rust writer/reader transport thread for a connected stream. */
class NativeTransport(val handle: Long) {
    private val closed = AtomicBoolean(false)

    /** Blocks up to [timeoutMs]; returns true once the transport has closed. */
    fun awaitClosed(timeoutMs: Long = 500): Boolean = NativeCore.transportWaitClosed(handle, timeoutMs)

    fun close() {
        if (closed.compareAndSet(false, true)) NativeCore.transportDestroy(handle)
    }
}
