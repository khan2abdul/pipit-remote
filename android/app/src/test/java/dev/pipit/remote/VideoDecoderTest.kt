package dev.pipit.remote

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VideoDecoderTest {
    @Test
    fun detectsIdrAndSpsNals() {
        assertTrue(isKeyframe(byteArrayOf(0, 0, 0, 1, 0x65, 0x11)))
        assertTrue(isKeyframe(byteArrayOf(0, 0, 1, 0x67, 0x42)))
        assertFalse(isKeyframe(byteArrayOf(0, 0, 1, 0x41, 0x11)))
        assertFalse(isKeyframe(byteArrayOf(1, 2, 3)))
        assertFalse(isKeyframe(ByteArray(0)))
    }
}
