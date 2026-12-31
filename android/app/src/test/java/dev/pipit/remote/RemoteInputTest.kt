package dev.pipit.remote

import androidx.compose.ui.geometry.Offset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RemoteInputTest {
    @Test
    fun mapsLettersAndDigitsToEvdev() {
        assertEquals(KeyStroke(30, false), KeyMap.strokeFor('a'))
        assertEquals(KeyStroke(30, true), KeyMap.strokeFor('A'))
        assertEquals(KeyStroke(57, false), KeyMap.strokeFor(' '))
        assertEquals(KeyStroke(2, false), KeyMap.strokeFor('1'))
        assertEquals(KeyStroke(11, false), KeyMap.strokeFor('0'))
        assertEquals(KeyStroke(28, false), KeyMap.strokeFor('\n'))
    }

    @Test
    fun mapsShiftedPunctuationWithShift() {
        assertEquals(KeyStroke(53, true), KeyMap.strokeFor('?'))
        assertEquals(KeyStroke(2, true), KeyMap.strokeFor('!'))
        assertEquals(KeyStroke(39, true), KeyMap.strokeFor(':'))
        assertEquals(KeyStroke(51, false), KeyMap.strokeFor(','))
    }

    @Test
    fun rejectsNonAsciiCharacters() {
        assertNull(KeyMap.strokeFor('é'))
        assertNull(KeyMap.strokeFor('€'))
        assertNull(KeyMap.strokeFor('क'))
    }

    @Test
    fun normalizesTouchInsideAndClampsEdges() {
        assertEquals(0.5 to 0.25, normalizePoint(Offset(640f, 180f), 1280, 720))
        assertEquals(0.0 to 0.0, normalizePoint(Offset(-10f, -5f), 1280, 720))
        assertEquals(1.0 to 1.0, normalizePoint(Offset(2000f, 1000f), 1280, 720))
        assertNull(normalizePoint(Offset(10f, 10f), 0, 720))
    }

    @Test
    fun mapsZoomedAndPannedTouchBackToVideo() {
        val center = Offset(1000f, 500f)
        val plain = mapTouchToVideo(Offset(1200f, 560f), center, 1200f, 600f, 1f, Offset.Zero)
        assertEquals(0.5 + 200.0 / 1200.0, plain!!.first, 0.0001)
        assertEquals(0.5 + 60.0 / 600.0, plain.second, 0.0001)
        // Zoom 2x around the box center: one quarter of the video width right of center
        // is half the video width right of center on screen.
        val zoomed = mapTouchToVideo(Offset(1300f, 650f), center, 1200f, 600f, 2f, Offset.Zero)
        assertEquals(0.5 + 150.0 / 1200.0, zoomed!!.first, 0.0001)
        assertEquals(0.5 + 75.0 / 600.0, zoomed.second, 0.0001)
        // Same screen point with pan 100 px right now maps 50 video px further left.
        val panned = mapTouchToVideo(Offset(1300f, 650f), center, 1200f, 600f, 2f, Offset(100f, 0f))
        assertEquals(0.5 + 100.0 / 1200.0, panned!!.first, 0.0001)
        assertEquals(0.5 + 75.0 / 600.0, panned.second, 0.0001)
        // Points in the letterbox are ignored.
        assertNull(mapTouchToVideo(Offset(10f, 10f), center, 1200f, 600f, 1f, Offset.Zero))
        val edge = mapTouchToVideo(Offset(0f, 0f), Offset(600f, 300f), 1200f, 600f, 1f, Offset.Zero)
        assertEquals(0.0 to 0.0, edge)
    }

    @Test
    fun clampsPanToScaledVideoBounds() {
        assertEquals(Offset.Zero, clampPan(Offset(50f, 50f), 1f, 1200f, 600f))
        assertEquals(Offset(600f, 300f), clampPan(Offset(900f, 500f), 2f, 1200f, 600f))
        assertEquals(Offset(-600f, -300f), clampPan(Offset(-900f, -500f), 2f, 1200f, 600f))
    }

    @Test
    fun scrollAccumulatesWholeSteps() {
        assertEquals(0, scrollSteps(20f, 40f))
        assertEquals(1, scrollSteps(40f, 40f))
        assertEquals(-2, scrollSteps(-90f, 40f))
        assertEquals(0, scrollSteps(10f, 0f))
    }

    @Test
    fun serializesInputMessagesForAgent() {
        val text = PipitJson.encodeToString(WireMessage.serializer(), InputButton("left", "down"))
        assertEquals("""{"type":"input.button","button":"left","state":"down"}""", text)
        val pointer = PipitJson.encodeToString(WireMessage.serializer(), InputPointer(0.25, 0.75))
        assertEquals("""{"type":"input.pointer","x":0.25,"y":0.75}""", pointer)
    }
}
