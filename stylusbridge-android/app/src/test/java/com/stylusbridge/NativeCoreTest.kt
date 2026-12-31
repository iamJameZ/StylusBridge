package com.stylusbridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NativeCoreTest {
    private fun packet(id: Int) = ByteArray(22) { id.toByte() }

    /** A 1-packet drain must report 22 bytes, never the whole scratch buffer size. */
    @Test fun drainReturnsActualDrainedByteCount() {
        val handle = NativeCore.create()
        try {
            assertTrue(NativeCore.writeBytes(handle, packet(1), 0, 22))
            val dst = ByteArray(22 * 8)
            assertEquals(22, NativeCore.drain(handle, dst, 100))
            assertEquals(1.toByte(), dst[0])
            assertEquals(0, NativeCore.drain(handle, dst, 5))
        } finally {
            NativeCore.destroy(handle)
        }
    }

    /** Teardown can race between reader/writer threads; destroy must be idempotent. */
    @Test fun destroyIsIdempotentAndInvalidatesHandle() {
        val handle = NativeCore.create()
        assertTrue(NativeCore.writeBytes(handle, packet(2), 0, 22))
        NativeCore.destroy(handle)
        NativeCore.destroy(handle)
        assertFalse(NativeCore.writeBytes(handle, packet(3), 0, 22))
        assertEquals(0, NativeCore.drain(handle, ByteArray(22), 5))
    }
}
