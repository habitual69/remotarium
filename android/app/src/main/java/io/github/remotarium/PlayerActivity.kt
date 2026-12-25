package io.github.remotarium

import android.annotation.SuppressLint
import android.app.AlertDialog
import android.net.Uri
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.annotation.OptIn
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.lifecycleScope
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.rt_mobile.Engine
import uniffi.rt_mobile.Kind
import uniffi.rt_mobile.Track

/** Whether the player shows or plays something of this type. */
@OptIn(UnstableApi::class)
fun Tracks.plays(type: Int) = isTypeSupported(type, /* allowExceedsCapabilities = */ true)

/** Plays a film or song, and what comes after it in its folder. */
@OptIn(UnstableApi::class)
class PlayerActivity : ComponentActivity() {
    companion object {
        const val PLACE = "place"
    }

    private lateinit var view: PlayerView
    private lateinit var title: TextView
    private var player: ExoPlayer? = null
    private var engine: Engine? = null
    private var tracks = emptyList<Track>()
    /** What played last. Kept when Android ends the app. */
    private var place = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        place = savedInstanceState?.getString(PLACE) ?: intent.getStringExtra(PLACE) ?: return finish()
        val margin = (resources.displayMetrics.density * 32).toInt()
        title = TextView(this).apply {
            setTextColor(0xFFE6E9ED.toInt())
            textSize = 20f
            setShadowLayer(6f, 0f, 0f, 0xFF000000.toInt())
            setPadding(margin, margin, margin, margin)
        }
        view = PlayerView(this).apply {
            setShowBuffering(PlayerView.SHOW_BUFFERING_WHEN_PLAYING)
            setShowSubtitleButton(true)
            setShowPreviousButton(true)
            setShowNextButton(true)
            controllerShowTimeoutMs = 4000
            setControllerVisibilityListener(PlayerView.ControllerVisibilityListener {
                label()
                if (it != View.VISIBLE) skipping = false
            })
        }
        setContentView(FrameLayout(this).apply {
            addView(view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
            addView(title, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        })
        label()
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, view).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
    }

    override fun onStart() {
        super.onStart()
        if (!isFinishing) begin()
    }

    /** Also when one comes back to it, because the stream may be another one by then. */
    private fun begin() {
        loading?.cancel()
        loading = lifecycleScope.launch {
            try {
                val engine = app.engine().also { engine = it }
                val list = engine.playlist(place)
                tracks = list.tracks
                if (player != null || isFinishing) return@launch
                val now = tracks[list.start]
                show(list.start, now.file.seen)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                trouble(e.words(), null) { begin() }
            }
        }
    }

    /** Ends with the screen, or a film would start where nobody sees it. */
    private var loading: Job? = null
    private var question: AlertDialog? = null

    private fun show(first: Int, at: Long) {
        // If the best decoder can't do it, another one may.
        val renderers = DefaultRenderersFactory(this).setEnableDecoderFallback(true)
        val new = ExoPlayer.Builder(this, renderers)
            .setSeekBackIncrementMs(10_000)
            .setSeekForwardIncrementMs(30_000)
            .setHandleAudioBecomingNoisy(true)
            .build()
        player = new
        val audio = androidx.media3.common.AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(if (tracks[first].file.kind == Kind.VIDEO) C.AUDIO_CONTENT_TYPE_MOVIE else C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        new.setAudioAttributes(audio, true)
        new.setMediaItems(tracks.map(::item), first, at)
        new.addListener(object : Player.Listener {
            override fun onPositionDiscontinuity(old: Player.PositionInfo, now: Player.PositionInfo, reason: Int) {
                if (old.mediaItemIndex == now.mediaItemIndex) return
                val before = tracks.getOrNull(old.mediaItemIndex) ?: return
                // Forgotten if it played to its end.
                val end = reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION
                engine?.remember(before.file.place, if (end) 0 else old.positionMs, lengths[before.file.place] ?: 0)
            }

            override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
                val track = tracks.getOrNull(new.currentMediaItemIndex) ?: return
                place = track.file.place
                label()
            }

            override fun onEvents(player: Player, events: Player.Events) {
                if (player.duration > 0) lengths[place] = player.duration
                label()
            }

            override fun onIsPlayingChanged(playing: Boolean) {
                view.keepScreenOn = playing
                if (!playing) remember()
            }

            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_READY && !usable(new.currentTracks)) return
                if (state == Player.STATE_ENDED) {
                    engine?.remember(place, 0, 0)
                    finish()
                }
            }

            override fun onPlayerError(e: PlaybackException) = explain(network = e.errorCode in 2000..2999)
        })
        view.player = new
        new.playWhenReady = true
        new.prepare()
        lifecycleScope.launch {
            while (isActive && player === new) {
                delay(5000)
                if (player === new && new.isPlaying) remember()
            }
        }
    }

    /** The name, while the buttons are there or one has to wait. */
    private fun label() {
        val p = player
        val waits = p == null || (p.playbackState == Player.STATE_BUFFERING && p.playWhenReady)
        title.text = place.substringAfterLast('/').substringAfter(':').substringBeforeLast('.') + if (waits) "\nLoading…" else ""
        title.visibility = if (waits || view.isControllerFullyVisible) View.VISIBLE else View.GONE
    }

    private val lengths = mutableMapOf<String, Long>()

    private fun item(track: Track): MediaItem {
        val subtitles = track.subtitles.map { s ->
            val name = s.name.substringBeforeLast('.')
            val language = name.substringAfterLast('.', "").takeIf { it.length in 2..3 }
            MediaItem.SubtitleConfiguration.Builder(Uri.parse(s.url))
                .setMimeType(when (s.name.substringAfterLast('.').lowercase()) {
                    "vtt" -> MimeTypes.TEXT_VTT
                    "ass", "ssa" -> MimeTypes.TEXT_SSA
                    else -> MimeTypes.APPLICATION_SUBRIP
                })
                .setLanguage(language)
                .setLabel(s.name)
                .setSelectionFlags(if (track.subtitles.size == 1) C.SELECTION_FLAG_DEFAULT else 0)
                .build()
        }
        return MediaItem.Builder()
            .setUri(track.url)
            .setMediaMetadata(MediaMetadata.Builder().setTitle(track.file.name).build())
            .setSubtitleConfigurations(subtitles)
            .build()
    }

    private fun remember() {
        val p = player ?: return
        // After an error the player knows the position still, but no longer the length.
        val length = lengths[place] ?: return
        if (p.playbackState != Player.STATE_ENDED) engine?.remember(place, p.currentPosition, length)
    }

    /** The player leaves out what it can't decode, without an error: one would see black, or hear nothing. */
    private fun usable(now: Tracks): Boolean {
        val film = tracks.firstOrNull { it.file.place == place }?.file?.kind == Kind.VIDEO
        val (picture, sound) = now.plays(C.TRACK_TYPE_VIDEO) to now.plays(C.TRACK_TYPE_AUDIO)
        if (film && !picture && (now.containsType(C.TRACK_TYPE_VIDEO) || !sound)) {
            explain(network = false)
            return false
        }
        val lacks = when {
            // Such as a concert in an .mp4. Some kinds of picture are not even told of.
            film && !picture -> "There is only sound in this file, or this device can't show its picture."
            now.containsType(C.TRACK_TYPE_AUDIO) && !sound -> "This device can't play the sound of this film."
            else -> null
        }
        if (lacks != null && told != place) {
            told = place
            Toast.makeText(this, lacks, Toast.LENGTH_LONG).show()
        }
        return true
    }

    private var told = ""

    private fun explain(network: Boolean) {
        player?.pause()
        val track = tracks.firstOrNull { it.file.place == place }
        val text = if (network) "The connection broke off." else "This device can't play this file. Another player, such as VLC, may."
        trouble(text, track.takeIf { !network }) {
            // The same file at the same point, with a fresh address.
            release()
            begin()
        }
    }

    private fun trouble(text: String, other: Track?, again: () -> Unit) {
        if (isFinishing || isDestroyed) return
        question?.dismiss()
        question = AlertDialog.Builder(this, android.R.style.Theme_Material_Dialog_Alert)
            .setMessage(text)
            .setPositiveButton("Try again") { _, _ -> again() }
            .setNegativeButton("Close") { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .apply {
                if (other != null) setNeutralButton("Open with…") { _, _ ->
                    openWith(other.file)?.let { Toast.makeText(this@PlayerActivity, it, Toast.LENGTH_LONG).show() }
                    finish()
                }
            }
            .show()
    }

    private fun release() {
        remember()
        view.player = null
        player?.release()
        player = null
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putString(PLACE, place)
    }

    override fun onStop() {
        super.onStop()
        loading?.cancel()
        // One who comes back starts anew.
        question?.dismiss()
        if (::view.isInitialized) release()
    }

    // Lint takes this method of Android's own Activity for an inner one of AndroidX.
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(e: KeyEvent): Boolean {
        val p = player
        val by = when (e.keyCode) {
            KeyEvent.KEYCODE_DPAD_LEFT -> -1
            KeyEvent.KEYCODE_DPAD_RIGHT -> 1
            else -> 0
        }
        // Left and right skip through the film, until one goes to the buttons with another key.
        if (p != null && by != 0 && (skipping || !view.isControllerFullyVisible)) {
            if (e.action == KeyEvent.ACTION_DOWN) {
                skipping = true
                if (by < 0) p.seekBack() else p.seekForward()
                view.showController()
            }
            return true
        }
        if (e.action == KeyEvent.ACTION_DOWN) skipping = false
        return super.dispatchKeyEvent(e) || view.dispatchKeyEvent(e)
    }

    private var skipping = false
}
