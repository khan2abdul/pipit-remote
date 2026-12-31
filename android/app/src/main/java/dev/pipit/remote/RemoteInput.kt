package dev.pipit.remote

import android.os.SystemClock
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.State
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.math.abs
import kotlin.math.hypot

data class KeyStroke(val keycode: Int, val needsShift: Boolean = false)

object KeyMap {
    const val ESC = 1
    const val BACKSPACE = 14
    const val TAB = 15
    const val ENTER = 28
    const val LEFTCTRL = 29
    const val LEFTSHIFT = 42
    const val LEFTALT = 56
    const val LEFTMETA = 125

    private val plain: Map<Char, Int> = buildMap {
        val letters = "abcde" to "30 48 46 32 18".split(" ").map(String::toInt)
        for (i in letters.first.indices) put(letters.first[i], letters.second[i])
        val letters2 = "fghij" to "33 34 35 23 36".split(" ").map(String::toInt)
        for (i in letters2.first.indices) put(letters2.first[i], letters2.second[i])
        val letters3 = "klmno" to "37 38 50 49 24".split(" ").map(String::toInt)
        for (i in letters3.first.indices) put(letters3.first[i], letters3.second[i])
        val letters4 = "pqrst" to "25 16 19 31 20".split(" ").map(String::toInt)
        for (i in letters4.first.indices) put(letters4.first[i], letters4.second[i])
        val letters5 = "uvwxyz" to "22 47 17 45 21 44".split(" ").map(String::toInt)
        for (i in letters5.first.indices) put(letters5.first[i], letters5.second[i])
        val digits = "1234567890" to "2 3 4 5 6 7 8 9 10 11".split(" ").map(String::toInt)
        for (i in digits.first.indices) put(digits.first[i], digits.second[i])
        put(' ', 57)
        put('-', 12)
        put('=', 13)
        put('[', 26)
        put(']', 27)
        put(';', 39)
        put('\'', 40)
        put('`', 41)
        put('\\', 43)
        put(',', 51)
        put('.', 52)
        put('/', 53)
    }

    private val shiftedBase: Map<Char, Char> = mapOf(
        '!' to '1', '@' to '2', '#' to '3', '$' to '4', '%' to '5',
        '^' to '6', '&' to '7', '*' to '8', '(' to '9', ')' to '0',
        '_' to '-', '+' to '=', '{' to '[', '}' to ']', ':' to ';',
        '"' to '\'', '~' to '`', '|' to '\\', '<' to ',', '>' to '.', '?' to '/',
    )

    fun strokeFor(char: Char): KeyStroke? {
        if (char in 'A'..'Z') {
            return plain[char.lowercaseChar()]?.let { KeyStroke(it, needsShift = true) }
        }
        if (char == '\n') return KeyStroke(ENTER)
        if (char == '\t') return KeyStroke(TAB)
        if (char.code < 0x20 || char.code > 0x7e) return null
        plain[char]?.let { return KeyStroke(it, needsShift = false) }
        shiftedBase[char]?.let { base ->
            plain[base]?.let { return KeyStroke(it, needsShift = true) }
        }
        return null
    }
}

fun normalizePoint(point: Offset, width: Int, height: Int): Pair<Double, Double>? {
    if (width <= 0 || height <= 0) return null
    val x = (point.x / width.toDouble()).coerceIn(0.0, 1.0)
    val y = (point.y / height.toDouble()).coerceIn(0.0, 1.0)
    return x to y
}

/**
 * Maps a touch point in the session box (with origin at the box top-left) to
 * 0..1 coordinates of the video, accounting for zoom and pan. The video is
 * centered in the box and scaled about its own center before pan is applied.
 * Returns null when the point is outside the visible video content.
 */
fun mapTouchToVideo(
    point: Offset,
    boxCenter: Offset,
    videoWidth: Float,
    videoHeight: Float,
    zoom: Float,
    pan: Offset,
): Pair<Double, Double>? {
    if (videoWidth <= 0f || videoHeight <= 0f || zoom <= 0f) return null
    val x = 0.5 + (point.x - pan.x - boxCenter.x) / (zoom * videoWidth)
    val y = 0.5 + (point.y - pan.y - boxCenter.y) / (zoom * videoHeight)
    if (x < 0.0 || x > 1.0 || y < 0.0 || y > 1.0) return null
    return x.coerceIn(0.0, 1.0) to y.coerceIn(0.0, 1.0)
}

fun clampPan(pan: Offset, zoom: Float, videoWidth: Float, videoHeight: Float): Offset {
    if (zoom <= 1.01f) return Offset.Zero
    val maxX = videoWidth * (zoom - 1f) / 2f
    val maxY = videoHeight * (zoom - 1f) / 2f
    return Offset(pan.x.coerceIn(-maxX, maxX), pan.y.coerceIn(-maxY, maxY))
}

fun scrollSteps(accumulatedPx: Float, stepPx: Float): Int {
    if (stepPx <= 0f) return 0
    return (accumulatedPx / stepPx).toInt()
}

private fun centroid(event: PointerEvent): Offset {
    val pressed = event.changes.filter { it.pressed }
    if (pressed.isEmpty()) return Offset.Zero
    var x = 0f
    var y = 0f
    for (change in pressed) {
        x += change.position.x
        y += change.position.y
    }
    return Offset(x / pressed.size, y / pressed.size)
}

private fun spread(event: PointerEvent): Float {
    val pressed = event.changes.filter { it.pressed }
    if (pressed.size < 2) return 0f
    val a = pressed[0].position
    val b = pressed[1].position
    return hypot((a.x - b.x).toDouble(), (a.y - b.y).toDouble()).toFloat()
}

fun Modifier.remoteTouch(
    enabled: Boolean,
    zoomState: State<Float>,
    panState: State<Offset>,
    videoSizeState: State<Offset>,
    onTransform: (Float, Offset) -> Unit,
    onPointer: (Double, Double) -> Unit,
    onButton: (String, Boolean) -> Unit,
    onScroll: (Double, Double) -> Unit,
): Modifier = this.then(
    Modifier.pointerInput(enabled) {
        if (!enabled) return@pointerInput
        val longPressTimeout = android.view.ViewConfiguration.getLongPressTimeout().toLong()
        val scrollStepPx = 40.dp.toPx()
        val moveIntervalNs = 8_000_000L
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            val boxCenter = Offset(size.width / 2f, size.height / 2f)
            val downPos = down.position
            val downTime = SystemClock.uptimeMillis()
            var mode = 0 // 0 undecided, 1 drag, 2 two fingers, 3 done
            var leftDown = false
            var scrollAccum = 0f
            var scrollSent = false
            var panSent = false
            var pinched = false
            var lastCentroid = downPos
            var lastSpread = 0f
            var lastMoveNs = 0L
            var lastPanPos = Offset.Zero

            fun map(point: Offset): Pair<Double, Double>? {
                val video = videoSizeState.value
                return mapTouchToVideo(
                    point = point,
                    boxCenter = boxCenter,
                    videoWidth = video.x,
                    videoHeight = video.y,
                    zoom = zoomState.value,
                    pan = panState.value,
                )
            }

            try {
                while (true) {
                    val event: PointerEvent? = if (mode == 0) {
                        val remaining = longPressTimeout - (SystemClock.uptimeMillis() - downTime)
                        if (remaining > 0) {
                            withTimeoutOrNull(remaining) { awaitPointerEvent() }
                        } else {
                            null
                        }
                    } else {
                        awaitPointerEvent()
                    }
                    if (event == null) {
                        if (mode == 0) {
                            map(downPos)?.let { (x, y) ->
                                onPointer(x, y)
                                onButton("right", true)
                                onButton("right", false)
                            }
                            mode = 3
                        }
                        continue
                    }
                    val pressed = event.changes.filter { it.pressed }
                    if (pressed.isEmpty()) {
                        when (mode) {
                            0 -> map(downPos)?.let { (x, y) ->
                                onPointer(x, y)
                                onButton("left", true)
                                onButton("left", false)
                            }

                            1 -> {
                                onButton("left", false)
                                leftDown = false
                            }

                            2 -> if (!pinched && !scrollSent && !panSent) {
                                map(lastCentroid)?.let { (x, y) ->
                                    onPointer(x, y)
                                    onButton("right", true)
                                    onButton("right", false)
                                }
                            }
                        }
                        break
                    }
                    if (mode == 3) continue
                    if (pressed.size >= 2) {
                        if (mode == 0) {
                            mode = 2
                            scrollAccum = 0f
                            lastCentroid = centroid(event)
                            lastSpread = spread(event)
                            pinched = false
                            scrollSent = false
                            panSent = false
                            continue
                        }
                        if (mode == 2) {
                            val next = centroid(event)
                            val nextSpread = spread(event)
                            val z = zoomState.value
                            val pan = panState.value
                            val spreadThreshold = maxOf(8f, lastSpread * 0.06f)
                            if (nextSpread > 0f && lastSpread > 0f && abs(nextSpread - lastSpread) > spreadThreshold) {
                                pinched = true
                                val ratio = nextSpread / lastSpread
                                val newZoom = (z * ratio).coerceIn(1f, 3f)
                                if (newZoom != z) {
                                    val factor = newZoom / z
                                    val fromCenter = next - pan - boxCenter
                                    val newPan = next - boxCenter - Offset(
                                        fromCenter.x * factor,
                                        fromCenter.y * factor,
                                    )
                                    onTransform(newZoom, newPan)
                                }
                            } else if (z > 1.01f) {
                                val delta = next - lastCentroid
                                if (delta.getDistance() > 0.5f) {
                                    panSent = true
                                    onTransform(z, pan + delta)
                                }
                            } else {
                                val deltaY = next.y - lastCentroid.y
                                scrollAccum += -deltaY
                                val steps = scrollSteps(scrollAccum, scrollStepPx)
                                if (steps != 0) {
                                    onScroll(0.0, steps.toDouble())
                                    scrollAccum -= steps * scrollStepPx
                                    scrollSent = true
                                }
                            }
                            lastCentroid = next
                            lastSpread = nextSpread
                            continue
                        }
                    }
                    if (mode == 2) {
                        lastCentroid = pressed[0].position
                        continue
                    }
                    if (pressed.size == 1) {
                        val change = pressed[0]
                        val pos = change.position
                        if (mode == 0) {
                            if ((pos - downPos).getDistance() > viewConfiguration.touchSlop) {
                                if (zoomState.value > 1.01f) {
                                    // When zoomed, dragging a finger moves the view instead of
                                    // dragging with the left button on the desktop.
                                    mode = 4
                                    lastPanPos = pos
                                    lastMoveNs = System.nanoTime()
                                } else {
                                    val start = map(downPos)
                                    if (start == null) {
                                        mode = 3
                                    } else {
                                        mode = 1
                                        onPointer(start.first, start.second)
                                        onButton("left", true)
                                        leftDown = true
                                        map(pos)?.let { (x, y) -> onPointer(x, y) }
                                        lastMoveNs = System.nanoTime()
                                    }
                                }
                            }
                        } else if (mode == 1) {
                            val now = System.nanoTime()
                            if (now - lastMoveNs >= moveIntervalNs) {
                                map(pos)?.let { (x, y) -> onPointer(x, y) }
                                lastMoveNs = now
                            }
                        } else if (mode == 4) {
                            val delta = pos - lastPanPos
                            if (delta.x != 0f || delta.y != 0f) {
                                onTransform(zoomState.value, panState.value + delta)
                                lastPanPos = pos
                            }
                        }
                        change.consume()
                    }
                }
            } finally {
                if (leftDown) onButton("left", false)
            }
        }
    },
)
