package com.stylusbridge

import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

/** Destination for stylus samples. Production uses [NativePacketSink]. */
interface PacketSink {
    /** [samples] holds [count] interleaved
     *  [toolType, action, x, y, pressure, tiltRad, orientationRad] tuples. */
    fun onSamples(width: Float, height: Float, samples: FloatArray, count: Int)

    /** Sends a control packet (e.g. tablet size) directly. */
    fun writePacket(toolType: Int, action: Int, x: Int, y: Int)
}

/** JNI-backed sink: zero allocations, native tilt math and ring buffer. */
class NativePacketSink(private val handle: Long) : PacketSink {
    override fun onSamples(width: Float, height: Float, samples: FloatArray, count: Int) {
        if (count > 0) NativeCore.onMotionEvent(handle, width, height, samples, count)
    }

    override fun writePacket(toolType: Int, action: Int, x: Int, y: Int) {
        NativeCore.writePacket(handle, toolType, action, x, y)
    }
}

/**
 * Kotlin fallback sink used by JVM unit tests (and when the native library is
 * unavailable). Produces byte-identical packets to the Rust implementation.
 */
class OutputStreamPacketSink(private val output: OutputStream) : PacketSink {
    private val buffer = ByteBuffer.allocate(22).order(ByteOrder.LITTLE_ENDIAN)

    override fun onSamples(width: Float, height: Float, samples: FloatArray, count: Int) {
        val stride = 7
        for (i in 0 until count.coerceAtMost(samples.size / stride)) {
            val o = i * stride
            sendSample(
                samples[o].toInt(),
                samples[o + 1].toInt(),
                samples[o + 2],
                samples[o + 3],
                samples[o + 4],
                samples[o + 5],
                samples[o + 6],
                width,
                height,
            )
        }
    }

    override fun writePacket(toolType: Int, action: Int, x: Int, y: Int) =
        writePacketFull(toolType, action, x, y, 0, 0, 0)

    private fun sendSample(
        toolType: Int, action: Int, x: Float, y: Float, pressure: Float,
        tiltRad: Float, orientationRad: Float, w: Float, h: Float,
    ) {
        val finalX = ((x / w) * 32767).toInt().coerceIn(0, 32767)
        val finalY = ((y / h) * 32767).toInt().coerceIn(0, 32767)
        val pressureInt = (pressure * 4096).toInt().coerceIn(0, 4096)
        val degrees = 180f / PI.toFloat()
        val tiltX = (atan2(-sin(orientationRad) * sin(tiltRad), cos(tiltRad)) * degrees).roundToInt()
        val tiltY = (atan2(cos(orientationRad) * sin(tiltRad), cos(tiltRad)) * degrees).roundToInt()
        writePacketFull(toolType, action, finalX, finalY, pressureInt, tiltX, tiltY)
    }

    private fun writePacketFull(
        toolType: Int, action: Int, x: Int, y: Int,
        pressure: Int, tiltX: Int, tiltY: Int,
    ) {
        synchronized(buffer) {
            buffer.clear()
            buffer.put(toolType.toByte())
            buffer.put(action.toByte())
            buffer.putInt(x)
            buffer.putInt(y)
            buffer.putInt(pressure)
            buffer.putInt(tiltX)
            buffer.putInt(tiltY)
            output.write(buffer.array(), 0, 22)
        }
    }
}
