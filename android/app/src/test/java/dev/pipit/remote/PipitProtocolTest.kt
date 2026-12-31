package dev.pipit.remote

import kotlinx.serialization.encodeToString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PipitProtocolTest {
    @Test
    fun helloUsesTypeDiscriminatorAndSnakeCase() {
        val text = PipitJson.encodeToString(WireMessage.serializer(), Hello())
        assertTrue(text.contains("\"type\":\"hello\""))
        assertTrue(text.contains("\"app_version\":\"0.1.0\""))
    }

    @Test
    fun decodesServerError() {
        val message = PipitJson.decodeFromString<WireMessage>(
            """{"type":"error","code":"bad_version","message":"unsupported","retryable":false}""",
        )
        assertEquals("bad_version", (message as ErrorMessage).code)
    }

    @Test
    fun encodesStatsReportWithSnakeCase() {
        val text = PipitJson.encodeToString(
            WireMessage.serializer(),
            StatsReport(decodedFps = 30, p95FrameMs = 42, droppedFrames = 1),
        )
        assertTrue(text.contains("\"type\":\"stats.report\""))
        assertTrue(text.contains("\"decoded_fps\":30"))
        assertTrue(text.contains("\"p95_frame_ms\":42"))
        assertTrue(text.contains("\"dropped_frames\":1"))
    }

    @Test
    fun protocolMismatchShowsUpdateRequired() {
        assertEquals("Update required", errorTitle("protocol_mismatch"))
        assertEquals("Update required", errorTitle("bad_version"))
        assertEquals("Connection failed", errorTitle("something_else"))
    }

    @Test
    fun decodesVideoConfig() {
        val message = PipitJson.decodeFromString<WireMessage>(
            """{"type":"video.config","codec":"h264","width":1280,"height":720,"fps":15,"bitrate_kbps":2500,"logical_width":1536,"logical_height":864,"keyframe_interval":30}""",
        ) as VideoConfig
        assertEquals(1280, message.width)
        assertEquals(720, message.height)
        assertEquals(1536, message.logicalWidth)
    }
}
