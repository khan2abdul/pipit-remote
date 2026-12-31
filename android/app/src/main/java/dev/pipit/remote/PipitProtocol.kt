package dev.pipit.remote

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("type")
sealed interface WireMessage

@Serializable
@SerialName("hello")
data class Hello(
    val v: Int = 1,
    @SerialName("app_version") val appVersion: String = "0.1.0",
) : WireMessage

@Serializable
@SerialName("hello.ok")
data class HelloOk(
    val v: Int,
    @SerialName("agent_version") val agentVersion: String,
    @SerialName("session_available") val sessionAvailable: Boolean,
) : WireMessage

@Serializable
@SerialName("error")
data class ErrorMessage(
    val code: String,
    val message: String,
    val retryable: Boolean,
) : WireMessage

@Serializable
@SerialName("pair.begin")
data class PairBegin(
    val code: String,
    @SerialName("device_name") val deviceName: String,
    val pubkey: String,
) : WireMessage

@Serializable
@SerialName("pair.pending")
data object PairPending : WireMessage

@Serializable
@SerialName("pair.result")
data class PairResult(
    val ok: Boolean,
    @SerialName("device_id") val deviceId: String? = null,
    val reason: String? = null,
) : WireMessage

@Serializable
@SerialName("auth.begin")
data class AuthBegin(
    @SerialName("device_id") val deviceId: String,
) : WireMessage

@Serializable
@SerialName("auth.challenge")
data class AuthChallenge(val nonce: String) : WireMessage

@Serializable
@SerialName("auth.proof")
data class AuthProof(val signature: String) : WireMessage

@Serializable
@SerialName("auth.ok")
data class AuthOk(@SerialName("session_id") val sessionId: String) : WireMessage

@Serializable
@SerialName("video.config")
data class VideoConfig(
    val codec: String,
    val width: Int,
    val height: Int,
    val fps: Int,
    @SerialName("bitrate_kbps") val bitrateKbps: Int,
    @SerialName("logical_width") val logicalWidth: Int,
    @SerialName("logical_height") val logicalHeight: Int,
    @SerialName("keyframe_interval") val keyframeInterval: Int,
) : WireMessage

@Serializable
@SerialName("quality.request")
data class QualityRequest(
    val fps: Int,
    @SerialName("bitrate_kbps") val bitrateKbps: Int,
) : WireMessage

@Serializable
@SerialName("input.pointer")
data class InputPointer(val x: Double, val y: Double) : WireMessage

@Serializable
@SerialName("input.button")
data class InputButton(val button: String, val state: String) : WireMessage

@Serializable
@SerialName("input.scroll")
data class InputScroll(val dx: Double, val dy: Double) : WireMessage

@Serializable
@SerialName("input.key")
data class InputKey(val keycode: Int, val state: String) : WireMessage

@Serializable
@SerialName("ping")
data class Ping(val ts: Long) : WireMessage

@Serializable
@SerialName("pong")
data class Pong(val ts: Long) : WireMessage

@Serializable
@SerialName("stats.report")
data class StatsReport(
    @SerialName("decoded_fps") val decodedFps: Int,
    @SerialName("p95_frame_ms") val p95FrameMs: Int,
    @SerialName("dropped_frames") val droppedFrames: Int,
) : WireMessage

@Serializable
@SerialName("session.end")
data class SessionEnd(val reason: String) : WireMessage

val PipitJson = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
}

fun errorTitle(code: String): String = when (code) {
    "locked_out" -> "Too many attempts"
    "protocol_mismatch", "bad_version" -> "Update required"
    "pairing_closed", "bad_code" -> "Pairing failed"
    "auth_failed" -> "Desktop rejected this phone"
    "not_paired" -> "Pair again"
    "session_busy" -> "Another phone is connected"
    "video_error" -> "Video failed"
    else -> "Connection failed"
}
