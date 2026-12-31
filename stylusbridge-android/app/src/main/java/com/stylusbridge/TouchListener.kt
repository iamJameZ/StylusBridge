package com.stylusbridge

import android.os.Build
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import java.io.OutputStream

/**
 * Streams one pointer to the desktop. With several pointers on the screen the
 * pen always wins: a resting palm neither blocks it nor lifts it.
 *
 * Each `MotionEvent` (including its historical samples) is handed to the
 * [PacketSink] in a single call, so the native path incurs one JNI transition
 * per event rather than one per 22-byte packet.
 */
class TouchListener(
    private val sink: PacketSink,
    private val stylusOnly: Boolean = false,
) : View.OnTouchListener, View.OnGenericMotionListener {

    private var samples = FloatArray(7 * 64)
    private var activePointerId = NO_POINTER

    /** Convenience for JVM tests and the Kotlin fallback sink. */
    constructor(output: OutputStream, stylusOnly: Boolean = false) : this(
        OutputStreamPacketSink(output), stylusOnly
    )

    override fun onTouch(v: View, event: MotionEvent): Boolean {
        if (standardAction(event) == MotionEvent.ACTION_DOWN) {
            v.parent?.requestDisallowInterceptTouchEvent(true)
            requestUnbuffered(v, event)
        }
        processEvent(v, event)
        return true
    }

    override fun onGenericMotion(v: View, event: MotionEvent): Boolean {
        v.parent?.requestDisallowInterceptTouchEvent(true)
        if (event.actionMasked == MotionEvent.ACTION_HOVER_ENTER) requestUnbuffered(v, event)
        processEvent(v, event)
        return true
    }

    /** Android normally holds motion events back until the next display frame. */
    private fun requestUnbuffered(view: View, event: MotionEvent) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            view.requestUnbufferedDispatch(InputDevice.SOURCE_CLASS_POINTER)
        } else if (standardAction(event) == MotionEvent.ACTION_DOWN) {
            view.requestUnbufferedDispatch(event)
        }
    }

    /** Samsung tablets use their own actions while the S Pen button is held. */
    private fun standardAction(event: MotionEvent) = when (event.actionMasked) {
        211 -> MotionEvent.ACTION_DOWN
        212 -> MotionEvent.ACTION_UP
        213 -> MotionEvent.ACTION_MOVE
        214 -> MotionEvent.ACTION_CANCEL
        else -> event.actionMasked
    }

    private fun processEvent(view: View, event: MotionEvent) {
        when (standardAction(event)) {
            MotionEvent.ACTION_DOWN -> {
                activePointerId = NO_POINTER
                pointerDown(view, event, 0)
            }

            MotionEvent.ACTION_POINTER_DOWN -> pointerDown(view, event, event.actionIndex)

            MotionEvent.ACTION_MOVE -> {
                val index = event.findPointerIndex(activePointerId)
                if (index >= 0) send(view, event, index, MotionEvent.ACTION_MOVE)
            }

            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val index = event.actionIndex
                if (event.getPointerId(index) == activePointerId) {
                    send(view, event, index, MotionEvent.ACTION_UP)
                    activePointerId = NO_POINTER
                }
            }

            MotionEvent.ACTION_CANCEL -> {
                if (activePointerId != NO_POINTER) send(view, event, 0, MotionEvent.ACTION_CANCEL)
                activePointerId = NO_POINTER
            }

            MotionEvent.ACTION_HOVER_ENTER,
            MotionEvent.ACTION_HOVER_MOVE,
            MotionEvent.ACTION_HOVER_EXIT -> {
                if (activePointerId == NO_POINTER && isAllowed(event.getToolType(0))) {
                    if (event.actionMasked == MotionEvent.ACTION_HOVER_ENTER) sendTabletSize(view)
                    send(view, event, 0, event.actionMasked)
                }
            }

            // Report a new button state immediately, as an ordinary move.
            MotionEvent.ACTION_BUTTON_PRESS,
            MotionEvent.ACTION_BUTTON_RELEASE -> {
                val index = event.findPointerIndex(activePointerId)
                if (index >= 0) {
                    send(view, event, index, MotionEvent.ACTION_MOVE)
                } else if (activePointerId == NO_POINTER && isPen(event.getToolType(0))) {
                    send(view, event, 0, MotionEvent.ACTION_HOVER_MOVE)
                }
            }
        }
    }

    private fun pointerDown(view: View, event: MotionEvent, index: Int) {
        val toolType = event.getToolType(index)
        if (!isAllowed(toolType)) return

        if (activePointerId != NO_POINTER) {
            val activeIndex = event.findPointerIndex(activePointerId)
            val activeIsPen = activeIndex >= 0 && isPen(event.getToolType(activeIndex))
            if (activeIsPen || !isPen(toolType)) return
            send(view, event, index, MotionEvent.ACTION_CANCEL)
        }
        activePointerId = event.getPointerId(index)
        sendTabletSize(view)
        send(view, event, index, MotionEvent.ACTION_DOWN)
    }

    private fun sendTabletSize(view: View) = sink.writePacket(
        toolType = TABLET_SIZE_TOOL_TYPE, action = TABLET_SIZE_ACTION, x = view.width, y = view.height
    )

    private fun isPen(toolType: Int) =
        toolType == MotionEvent.TOOL_TYPE_STYLUS || toolType == MotionEvent.TOOL_TYPE_ERASER

    private fun isAllowed(toolType: Int) =
        toolType != TOOL_TYPE_PALM && !(stylusOnly && toolType == MotionEvent.TOOL_TYPE_FINGER)

    /** Packs all historical samples plus the current one into a single buffer. */
    private fun send(view: View, event: MotionEvent, index: Int, action: Int) {
        val toolType = event.getToolType(index).toFloat()
        val isButtonPressed = (event.buttonState and MotionEvent.BUTTON_STYLUS_PRIMARY) != 0
        val actionWithButton = if (isButtonPressed) action or 32 else action
        val history = event.historySize
        val count = history + 1

        if (samples.size < count * STRIDE) {
            samples = FloatArray(count * STRIDE)
        }

        for (i in 0 until history) {
            val o = i * STRIDE
            samples[o] = toolType
            samples[o + 1] = actionWithButton.toFloat()
            samples[o + 2] = event.getHistoricalX(index, i)
            samples[o + 3] = event.getHistoricalY(index, i)
            samples[o + 4] = event.getHistoricalPressure(index, i)
            samples[o + 5] = event.getHistoricalAxisValue(MotionEvent.AXIS_TILT, index, i)
            samples[o + 6] = event.getHistoricalAxisValue(MotionEvent.AXIS_ORIENTATION, index, i)
        }

        val o = history * STRIDE
        samples[o] = toolType
        samples[o + 1] = actionWithButton.toFloat()
        samples[o + 2] = event.getX(index)
        samples[o + 3] = event.getY(index)
        samples[o + 4] = event.getPressure(index)
        samples[o + 5] = event.getAxisValue(MotionEvent.AXIS_TILT, index)
        samples[o + 6] = event.getAxisValue(MotionEvent.AXIS_ORIENTATION, index)

        sink.onSamples(view.width.toFloat(), view.height.toFloat(), samples, count)
    }

    private companion object {
        const val NO_POINTER = -1
        const val TOOL_TYPE_PALM = 5 // Hidden MotionEvent.TOOL_TYPE_PALM
        const val STRIDE = 7
        const val TABLET_SIZE_TOOL_TYPE = 100
        const val TABLET_SIZE_ACTION = 64
    }
}
