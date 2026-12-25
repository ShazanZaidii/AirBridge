package com.shazan.airbridge.control.trackpad

import android.content.Context
import android.content.SharedPreferences
import android.content.pm.ActivityInfo
import android.os.Build
import android.os.Bundle
import android.view.HapticFeedbackConstants
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.mandatorySystemGestures
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ScreenShare
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Compress
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.DesktopWindows
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Fullscreen
import androidx.compose.material.icons.filled.FullscreenExit
import androidx.compose.material.icons.filled.Gesture
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardHide
import androidx.compose.material.icons.filled.LaptopMac
import androidx.compose.material.icons.filled.PanTool
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material.icons.filled.SwapVert
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.motionEventSpy
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.shazan.airbridge.R
import com.shazan.airbridge.connection.PeerInfo
import com.shazan.airbridge.connection.pairing.PairStore
import com.shazan.airbridge.control.InputRouter
import com.shazan.airbridge.control.NetHooks
import com.shazan.airbridge.control.keyboard.RemoteKeyboard
import com.shazan.airbridge.control.keyboard.RemoteKeyboardController
import com.shazan.airbridge.control.screen.MirrorRouting
import com.shazan.airbridge.control.screen.MirrorScreen
import com.shazan.airbridge.control.screen.MirrorSink
import com.shazan.airbridge.control.screen.MirrorQuality
import com.shazan.airbridge.control.screen.Notice
import com.shazan.airbridge.control.screen.ScreenShortcuts
import com.shazan.airbridge.control.screen.MirrorInfo
import com.shazan.airbridge.control.screen.ShortcutRail
import com.shazan.airbridge.control.screen.ShortcutStrip
import com.shazan.airbridge.ui.Screen
import kotlinx.coroutines.delay

/**
 * The phone as an input device for a desktop peer: **Trackpad**, **Keyboard** and **Screen**
 * (mirror sink, §8.7) modes. Input is direct mode (§8.1); the peer's lease answers (`ctl_busy`,
 * §8.6) are shown as a non-blocking banner.
 */
class TrackpadActivity : ComponentActivity() {

    enum class Mode(val labelRes: Int, val icon: ImageVector) {
        Trackpad(R.string.tp_mode_trackpad, Icons.Default.TouchApp),
        Keyboard(R.string.tp_mode_keyboard, Icons.Default.Keyboard),
        Screen(R.string.tp_mode_screen, Icons.AutoMirrored.Filled.ScreenShare),
    }

    companion object {
        /** Peer id to drive (from the device card's "Use as trackpad"). */
        const val EXTRA_PEER = "peer"
        /** [Mode] name to open in (the device card's Trackpad / Keyboard / Screen buttons). */
        const val EXTRA_MODE = "mode"
        private val DESKTOPS = setOf("macos", "windows", "linux")
        private const val PREF_PEER = "TRACKPAD_PEER"
        private const val PREF_NATURAL = "TP_NATURAL_SCROLL"
        private const val PREF_MODE = "TP_MODE"
        private const val PREF_FIRM = "TP_FIRM_PRESS"
        private const val PREF_HYBRID = "TP_SCREEN_HYBRID"
        private const val BUSY_SHOW_MS = 3000L
    }

    private val sender = TrackpadSender()
    private val keyboard by lazy { RemoteKeyboardController(sender) }
    private val mirror = MirrorSink()
    private var resumed by mutableStateOf(false)
    private var resumeCount by mutableStateOf(0)
    /** Peer picked by the user (or passed in [EXTRA_PEER]); input only ever goes to this one. */
    private var chosenId by mutableStateOf<String?>(null)
    /** Mode asked for by an intent that arrived while open. */
    private var modeRequest by mutableStateOf<Mode?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        InputRouter.install(this)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        // Always landscape, whichever way the phone is held and whatever auto-rotate is set to (the sensor
        // only picks which landscape side). Touch coordinates are the window's, so swipe directions always
        // match the landscape screen. The layout still adapts if a large screen ignores the request.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) setTranslucent(false)
        if (Build.VERSION.SDK_INT != Build.VERSION_CODES.O) {
            try { requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE } catch (_: Throwable) {}
        }
        // Works over the lock screen like v1 (the manifest says so too; this covers older releases).
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        } else {
            @Suppress("DEPRECATION")
            window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON)
        }
        WindowCompat.setDecorFitsSystemWindows(window, false)
        // Edge to edge with the bars hidden: the window always reaches into the cutout band on the
        // short edges (the default for targetSdk 35+ on Android 15+, explicit for older releases) and
        // the content avoids it through WindowInsets.displayCutout. Consistent on every release.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        hideSystemBars()

        val prefs = getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE)
        MirrorQuality.load(prefs)
        OsGestureGuard.restore(this) // leftovers from a crash, before anything is switched again
        OsGestureGuard.startSession()
        chosenId = prefs.getString(PREF_PEER, null)
        takePeerExtra(intent, prefs)
        intent?.getStringExtra(EXTRA_MODE)?.let { m -> Mode.entries.firstOrNull { it.name == m } }
            ?.let { prefs.edit().putString(PREF_MODE, it.name).apply() }
        FirmPress.calibrator.load(prefs)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Tp.Accent, surface = Tp.Surface, background = Tp.Background)) {
                TrackpadScreen(prefs)
            }
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        takePeerExtra(intent, getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE))
        intent.getStringExtra(EXTRA_MODE)?.let { m -> Mode.entries.firstOrNull { it.name == m } }?.let { modeRequest = it }
    }

    private fun takePeerExtra(i: android.content.Intent?, prefs: SharedPreferences) {
        val id = i?.getStringExtra(EXTRA_PEER)?.takeIf { it.isNotBlank() } ?: return
        chosenId = id
        prefs.edit().putString(PREF_PEER, id).apply()
    }

    override fun onResume() {
        super.onResume()
        hideSystemBars()
        // OEM multi-finger gestures off while we are in front (only verified keys; see OsGestureGuard).
        OsGestureGuard.engage(this, getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE))
        InputRouter.refreshPeers()
        resumed = true
        resumeCount++
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideSystemBars()
    }

    override fun onPause() {
        super.onPause()
        resumed = false
        InputRouter.driving = null
        keyboard.releaseAll()
        sender.releaseAll()
        mirror.stop() // §8.7: mirror_stop on pause (restarted by the effect on resume)
        NetHooks.setBubbleSuppressed("trackpad", false)
        NetHooks.setBubbleSuppressed("mirror", false)
        OsGestureGuard.restore(this)
        FirmPress.calibrator.save(getSharedPreferences("AirBridgePrefs", Context.MODE_PRIVATE))
    }

    override fun onStop() {
        super.onStop()
        OsGestureGuard.restore(this) // idempotent backstops
    }

    override fun onDestroy() {
        super.onDestroy()
        OsGestureGuard.restore(this)
        mirror.release()
    }

    private fun hideSystemBars() {
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    @Composable
    private fun TrackpadScreen(prefs: SharedPreferences) {
        val view = LocalView.current
        val context = LocalContext.current
        val noMotion = remember { reducedMotion(context) }
        val peers by InputRouter.peers.collectAsState()
        val capsMap by InputRouter.capsByPeer.collectAsState()
        val busyMap by InputRouter.busyByPeer.collectAsState()
        val controlledBy by InputRouter.controlledBy.collectAsState()
        val paired by PairStore.peers.collectAsState()
        // Ready peers this phone can drive (PeerBus lists ready sessions): computers, and phones whose
        // AirBridge Universal Control service is on (they advertise ctl_target).
        val desktops = peers.filter { canDrive(it) }
        val chosenPaired = paired.firstOrNull { it.id == chosenId && (it.plat in DESKTOPS || it.plat == "android") }
        // §8.6 "No loops": never drive the peer that is controlling this phone. Input only goes to the
        // chosen peer while it is ready; without a (still paired) choice, the first ready desktop.
        val active = if (chosenPaired != null) desktops.firstOrNull { it.id == chosenPaired.id && it.id != controlledBy }
        else desktops.firstOrNull { it.id != controlledBy }
        val wanted: String? = chosenPaired?.name ?: desktops.firstOrNull()?.name
        val blocker: PeerInfo? = desktops.firstOrNull { it.id == controlledBy }
            ?.takeIf { active == null && (chosenPaired == null || it.id == chosenPaired.id) }
        var mode by remember {
            mutableStateOf(Mode.entries.firstOrNull { it.name == prefs.getString(PREF_MODE, null) } ?: Mode.Trackpad)
        }
        var natural by remember { mutableStateOf(prefs.getBoolean(PREF_NATURAL, true)) }
        var firm by remember { mutableStateOf(prefs.getBoolean(PREF_FIRM, true)) }
        var screenKeyboard by remember { mutableStateOf(false) }
        /** Screen mode with no bar and no shortcut rails: the picture as large as the screen allows. */
        var screenFull by remember { mutableStateOf(false) }
        /** Full screen with a trackpad beside the picture (instead of the shortcut rails): touch it or use the pad. */
        var hybrid by remember { mutableStateOf(prefs.getBoolean(PREF_HYBRID, false)) }
        fun setHybrid(on: Boolean) {
            hybrid = on
            prefs.edit().putBoolean(PREF_HYBRID, on).apply()
        }
        var showStats by remember { mutableStateOf(false) }
        val gestureLog by com.shazan.airbridge.debug.GestureDebug.enabled.collectAsState()
        LaunchedEffect(Unit) { com.shazan.airbridge.debug.GestureDebug.setEnabled(prefs.getBoolean(com.shazan.airbridge.debug.GestureDebug.PREF_OVERLAY, false)) }
        var mirrorRun by remember { mutableStateOf(0) } // bump to restart the stream
        val trackpadPrefs by rememberUpdatedState(TrackpadPrefs(naturalScroll = natural, firmPress = firm))

        SideEffect {
            FirmPress.enabled = firm
            InputRouter.driving = if (resumed) active?.id else null
            sender.targetPlatform = active?.platform ?: "macos"
            if (sender.peerId != active?.id) {
                keyboard.releaseAll() // to the previous peer, before switching
                sender.peerId = active?.id
            }
            val caps = active?.let { capsMap[it.id] }
            keyboard.onPeerCaps(caps?.on, caps?.seq)
        }

        // §5: the clipboard bubble hides while these screens are in front.
        LaunchedEffect(resumed, mode) {
            NetHooks.setBubbleSuppressed("trackpad", resumed && mode != Mode.Screen)
            NetHooks.setBubbleSuppressed("mirror", resumed && mode == Mode.Screen)
        }

        val osLosses by OsGestureGuard.losses.collectAsState()
        val osBannerDismissed by OsGestureGuard.dismissed.collectAsState()
        val busy = active?.let { busyMap[it.id] }
        LaunchedEffect(busy) {
            if (busy != null) {
                // Pre-empted (§8.6): the peer drops our input; release anything we hold locally.
                keyboard.releaseAll()
                sender.releaseAll()
                delay((BUSY_SHOW_MS - (System.currentTimeMillis() - busy.atMillis)).coerceAtLeast(0))
                active?.id?.let(InputRouter::clearBusy)
            }
        }

        fun switchMode(m: Mode) {
            if (m == mode) return
            keyboard.releaseAll()
            sender.releaseAll()
            mode = m
            prefs.edit().putString(PREF_MODE, m.name).apply()
            view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        }

        LaunchedEffect(modeRequest) {
            modeRequest?.let { switchMode(it); modeRequest = null }
        }

        BackHandler(enabled = mode == Mode.Screen && screenKeyboard) {
            keyboard.releaseAll()
            screenKeyboard = false
        }

        BoxWithConstraints(Modifier.fillMaxSize().background(Tp.Background)) {
            val landscape = maxWidth > maxHeight
            val compact = maxWidth < 600.dp
            val narrow = maxWidth < 480.dp
            val portraitKeyboardHeight = min(maxWidth * 0.75f, maxHeight * 0.55f)
            val windowW = constraints.maxWidth
            val windowH = constraints.maxHeight

            // Screen mode stream lifecycle: start while resumed with a capable peer; stop otherwise.
            val mirrorPeer = active?.takeIf { mode == Mode.Screen && resumed && "mirror_source" in it.caps }
            if (mode == Mode.Screen) MirrorRouting(mirror)
            // How sharp and how smooth (the picture menu): Auto is this screen's size and this display's refresh rate.
            val quality by MirrorQuality.choice.collectAsState()
            val displayHz = remember { (if (android.os.Build.VERSION.SDK_INT >= 30) display?.refreshRate else @Suppress("DEPRECATION") windowManager.defaultDisplay.refreshRate)?.let { Math.round(it) } ?: 60 }
            // The display picked on that computer; until then it shows the one its pointer is on.
            var displayId by remember(active?.id) { mutableStateOf<String?>(null) }
            val shown by mirror.info.collectAsState()
            LaunchedEffect(mirrorPeer?.id, windowW, windowH, mirrorRun, resumeCount, quality, displayId) {
                val (qw, qh) = MirrorQuality.fit(minOf(windowW, MirrorSink.MAX_W), minOf(windowH, MirrorSink.MAX_H), quality.resolution)
                if (mirrorPeer != null) mirror.start(
                    mirrorPeer.id, qw, qh,
                    computerLabel = when (mirrorPeer.platform) { "macos" -> "Mac"; "android" -> mirrorPeer.name; else -> "PC" },
                    sourceIsPhone = mirrorPeer.platform == "android",
                    fps = MirrorQuality.fps(quality.fps, displayHz),
                    displayId = displayId,
                )
                else mirror.stop()
            }

            // Cutout handling: the bar and every surface stay out of the camera band; the keyboard's
            // background runs under it while its keys fill exactly the camera-free width.
            val safeSides = WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom)
            val full = mode == Mode.Screen && screenFull
            Column(Modifier.fillMaxSize()) {
                if (!full) TopBar(
                    modifier = Modifier.windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Top)),
                    desktops = desktops,
                    choices = targetChoices(peers, paired, controlledBy),
                    screen = shown.takeIf { mirrorPeer != null },
                    active = active,
                    wanted = wanted,
                    controlledBy = controlledBy,
                    mode = mode,
                    compact = compact,
                    narrow = narrow,
                    natural = natural,
                    firm = firm,
                    screenKeyboard = screenKeyboard,
                    onChoose = { p ->
                        chosenId = p.id
                        prefs.edit().putString(PREF_PEER, p.id).apply()
                    },
                    onDisplay = { displayId = it },
                    onMode = ::switchMode,
                    onToggleStats = { showStats = !showStats },
                    onToggleGestureLog = {
                        val on = !gestureLog
                        com.shazan.airbridge.debug.GestureDebug.setEnabled(on)
                        prefs.edit().putBoolean(com.shazan.airbridge.debug.GestureDebug.PREF_OVERLAY, on).apply()
                    },
                    onToggleNatural = {
                        natural = !natural
                        prefs.edit().putBoolean(PREF_NATURAL, natural).apply()
                    },
                    onToggleFirm = {
                        firm = !firm
                        prefs.edit().putBoolean(PREF_FIRM, firm).apply()
                    },
                    onToggleScreenKeyboard = {
                        if (screenKeyboard) keyboard.releaseAll()
                        screenKeyboard = !screenKeyboard
                    },
                    onToggleFull = { screenFull = true },
                    quality = quality,
                    displayHz = displayHz,
                    onQuality = { MirrorQuality.set(prefs, it) },
                    onClose = { finish() },
                )
                Box(Modifier.fillMaxWidth().weight(1f)) {
                    when (mode) {
                        Mode.Trackpad -> TrackpadSurface(active, wanted, blocker, trackpadPrefs, Modifier.fillMaxSize().windowInsetsPadding(safeSides).padding(12.dp))
                        Mode.Keyboard -> Column(Modifier.fillMaxSize()) {
                            if (!landscape) TrackpadSurface(active, wanted, blocker, trackpadPrefs, Modifier.fillMaxWidth().weight(1f).windowInsetsPadding(safeSides).padding(12.dp))
                            KeyboardPanel(
                                active,
                                if (landscape) Modifier.fillMaxWidth().weight(1f)
                                else Modifier.fillMaxWidth().height(portraitKeyboardHeight),
                                safeSides,
                            )
                        }
                        Mode.Screen -> Column(Modifier.fillMaxSize().then(if (screenKeyboard) Modifier else Modifier.windowInsetsPadding(safeSides))) {
                            val platform = active?.platform ?: "macos"
                            val left = remember(platform) { ScreenShortcuts.left(platform) }
                            val right = remember(platform) { ScreenShortcuts.right(platform) }
                            val exitFullTile = remember {
                                listOf(
                                    com.shazan.airbridge.control.screen.Shortcut(com.shazan.airbridge.control.screen.HYBRID, getString(R.string.tp_mode_trackpad), Icons.Default.TouchApp, getString(R.string.tp_layout_hybrid)),
                                    com.shazan.airbridge.control.screen.Shortcut(com.shazan.airbridge.control.screen.EXIT_FULL, getString(R.string.tp_exit_full_short), Icons.Default.FullscreenExit, getString(R.string.tp_exit_full_screen)),
                                )
                            }
                            val onShortcut: (String) -> Unit = { a ->
                                if (a == com.shazan.airbridge.control.screen.EXIT_FULL) screenFull = false
                                else if (a == com.shazan.airbridge.control.screen.HYBRID) setHybrid(true)
                                else if (a == com.shazan.airbridge.control.screen.KEYBOARD_TOGGLE) {
                                    if (screenKeyboard) keyboard.releaseAll()
                                    screenKeyboard = !screenKeyboard
                                } else sender.action(a) // logged by the gesture trace
                            }
                            val activeTiles = if (screenKeyboard) setOf(com.shazan.airbridge.control.screen.KEYBOARD_TOGGLE) else emptySet()
                            val mirrorInfo by mirror.info.collectAsState()
                            val picture: @Composable (Modifier) -> Unit = { m ->
                                MirrorScreen(
                                    sink = mirror,
                                    sender = sender,
                                    peerName = active?.name,
                                    supported = active?.let { "mirror_source" in it.caps } ?: false,
                                    showStats = showStats,
                                    platform = active?.platform ?: "",
                                    onRetry = { mirrorRun++ },
                                    modifier = m,
                                )
                            }
                            BoxWithConstraints(
                                Modifier.fillMaxWidth().weight(1f)
                                    .then(if (screenKeyboard) Modifier.windowInsetsPadding(safeSides.only(WindowInsetsSides.Horizontal)) else Modifier),
                            ) {
                                val aspect = mirrorInfo?.let { it.w.toFloat() / it.h } ?: (16f / 10f)
                                if (full && hybrid) {
                                    // Full screen with a trackpad: the picture as large as it can be on the left, a
                                    // vertical trackpad in the rest (never narrower than a thumb's sweep).
                                    val bottom = if (screenKeyboard) 0.dp else Tp.SwipeMargin
                                    val top = Tp.TopMargin
                                    val gap = 6.dp
                                    val pw = minOf(maxWidth - Tp.HybridPadMin - gap, (maxHeight - bottom - top) * aspect)
                                    Row(Modifier.fillMaxSize().padding(top = top)) {
                                        picture(Modifier.width(pw).height(pw / aspect))
                                        Column(Modifier.weight(1f).fillMaxHeight().padding(start = gap, end = gap, bottom = bottom)) {
                                            HybridBar(
                                                screenKeyboard = screenKeyboard,
                                                onRails = { setHybrid(false) },
                                                onKeyboard = { onShortcut(com.shazan.airbridge.control.screen.KEYBOARD_TOGGLE) },
                                                onExit = { screenFull = false },
                                            )
                                            TrackpadSurface(active, wanted, blocker, trackpadPrefs, Modifier.fillMaxWidth().weight(1f).padding(top = gap), compact = true)
                                        }
                                    }
                                } else if (full) {
                                    // Full screen: the picture as large as it can be at its own shape first. Only the room
                                    // left beside it is used: shortcut rails when it is wide enough, else a small pill.
                                    val bottom = if (screenKeyboard) 0.dp else Tp.SwipeMargin
                                    // A thin margin at the top too: a touch at the very edge can start the notification shade.
                                    val top = Tp.TopMargin
                                    val pw = minOf(maxWidth, (maxHeight - bottom - top) * aspect)
                                    val ph = pw / aspect
                                    val side = (maxWidth - pw) / 2
                                    val rails = side >= 64.dp
                                    Row(Modifier.fillMaxSize().padding(top = top), horizontalArrangement = Arrangement.Center) {
                                        if (rails) ShortcutRail(left, side.coerceAtMost(112.dp), active != null, onShortcut, active = activeTiles)
                                        picture(Modifier.width(pw).height(ph))
                                        if (rails) ShortcutRail(right + exitFullTile, side.coerceAtMost(112.dp), active != null, onShortcut, active = activeTiles)
                                    }
                                    if (!rails) FullScreenPill(
                                        screenKeyboard = screenKeyboard,
                                        vertical = side >= 44.dp,
                                        onKeyboard = { onShortcut(com.shazan.airbridge.control.screen.KEYBOARD_TOGGLE) },
                                        onHybrid = { setHybrid(true) },
                                        onExit = { screenFull = false },
                                        modifier = Modifier.align(if (side >= 44.dp) Alignment.CenterEnd else Alignment.TopEnd).padding(4.dp),
                                    )
                                } else if (maxWidth > maxHeight) {
                                    // The picture is letterboxed left and right: the shortcuts fill those bands. It ends
                                    // above Android's swipe-home strip, so its width comes from the height left above it.
                                    val pictureH = maxHeight - (if (screenKeyboard) 0.dp else Tp.SwipeMargin)
                                    // The rails sit right against the picture; any width left over goes to the outer
                                    // (curved) edges, never to a black band between the rails and the picture.
                                    val pictureW = minOf(pictureH * aspect, maxWidth - 64.dp * 2)
                                    val railW = ((maxWidth - pictureW) / 2).coerceIn(64.dp, 112.dp)
                                    Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.Center) {
                                        ShortcutRail(left, railW, active != null, onShortcut, active = activeTiles)
                                        // A thin margin above the bottom edge, so a drag near it isn't taken as swipe-home
                                        // (taps there do reach the app).
                                        picture(Modifier.width(pictureW).fillMaxHeight().padding(bottom = if (screenKeyboard) 0.dp else Tp.SwipeMargin))
                                        ShortcutRail(right, railW, active != null, onShortcut, active = activeTiles)
                                    }
                                } else Column(Modifier.fillMaxSize()) {
                                    picture(Modifier.fillMaxWidth().weight(1f))
                                    ShortcutStrip(left + right, active != null, onShortcut, active = activeTiles,
                                        modifier = Modifier.padding(bottom = Tp.SwipeMargin))
                                }
                            }
                            if (screenKeyboard) KeyboardPanel(active, Modifier.fillMaxWidth().fillMaxHeight(0.5f), safeSides)
                        }
                    }
                    if (gestureLog && mode != Mode.Keyboard) GestureLogOverlay(Modifier.align(Alignment.TopStart).padding(start = 20.dp, top = 16.dp))
                    // Keyboard / Screen modes: say clearly that nothing is being sent.
                    if (active == null && mode != Mode.Trackpad && !(mode == Mode.Keyboard && !landscape)) {
                        StatusBanner(
                            when {
                                blocker != null -> stringResource(R.string.tp_controlled_by, blocker.name)
                                wanted != null -> stringResource(R.string.tp_not_connected_to, wanted)
                                else -> stringResource(R.string.tp_no_computer)
                            },
                            Modifier.align(Alignment.TopCenter).padding(top = 8.dp),
                        )
                    }
                    // The system keeps taking 3-finger touches (OEM screenshot / split screen): say so, once.
                    androidx.compose.animation.AnimatedVisibility(
                        visible = mode != Mode.Keyboard && OsGestureGuard.shouldShowBanner(osLosses, osBannerDismissed, prefs),
                        enter = if (noMotion) EnterTransition.None else fadeIn(tween(150)) + slideInVertically(tween(200)) { it / 2 },
                        exit = if (noMotion) ExitTransition.None else fadeOut(tween(150)),
                        modifier = Modifier.align(Alignment.BottomCenter).windowInsetsPadding(safeSides).padding(16.dp),
                    ) {
                        OsGestureBanner(
                            onOpenSettings = {
                                OsGestureGuard.dismiss()
                                try { startActivity(OsGestureGuard.settingsIntent(this@TrackpadActivity)) } catch (_: Throwable) {
                                    try { startActivity(android.content.Intent(android.provider.Settings.ACTION_SETTINGS)) } catch (_: Throwable) {}
                                }
                            },
                            onDontShowAgain = { OsGestureGuard.dontShowAgain(prefs) },
                            onDismiss = { OsGestureGuard.dismiss() },
                        )
                    }
                    // Non-blocking lease banner: no pointer handlers, touches pass through.
                    androidx.compose.animation.AnimatedVisibility(
                        visible = busy != null,
                        enter = if (noMotion) EnterTransition.None else fadeIn(tween(150)) + slideInVertically(tween(200)) { -it / 2 },
                        exit = if (noMotion) ExitTransition.None else fadeOut(tween(150)),
                        modifier = Modifier.align(Alignment.TopCenter).padding(top = 8.dp),
                    ) {
                        BusyBanner(busy?.holder ?: "")
                    }
                }
            }
        }
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Composable
    private fun TrackpadSurface(active: PeerInfo?, wanted: String?, blocker: PeerInfo?, prefs: TrackpadPrefs, modifier: Modifier, compact: Boolean = false) {
        val view = LocalView.current
        val current by rememberUpdatedState(prefs)
        val pressure = remember { com.shazan.airbridge.control.trackpad.PressureFeed() }
        val padLabel = stringResource(R.string.tp_mode_trackpad)
        Box(
            modifier.clip(RoundedCornerShape(16.dp)).background(Tp.Surface)
                .border(1.dp, Tp.SurfaceHigh, RoundedCornerShape(16.dp))
                .semantics { contentDescription = padLabel }
                // Keeps edge back/home swipes off the pad where Android allows it (≤ 200 dp per edge).
                // It cannot stop OEM three-finger gestures; see OsGestureGuard.
                .systemGestureExclusion()
                .motionEventSpy(pressure::onMotionEvent) // raw pressure for firm press
                .pointerInput(Unit) {
                    trackpadGestures(
                        sender, { current },
                        haptic = { view.performHapticFeedback(it) },
                        onSystemTookGesture = OsGestureGuard::onLoss,
                        pressure = pressure,
                    )
                },
            contentAlignment = Alignment.Center,
        ) {
            if (active == null && blocker != null) {
                Notice(
                    stringResource(R.string.tp_controlled_by, blocker.name),
                    stringResource(R.string.tp_controlled_body, blocker.name),
                    actionLabel = stringResource(R.string.tp_stop_controlled),
                    onAction = { InputRouter.stopBeingControlled() },
                )
            } else if (active == null && wanted != null) {
                Notice(stringResource(R.string.tp_not_connected_to, wanted), stringResource(R.string.tp_not_connected_body, wanted))
            } else if (active == null) {
                Notice(stringResource(R.string.tp_no_computer), stringResource(R.string.tp_no_computer_body))
            } else if (!compact) {
                Text(
                    if (active.platform == "android") stringResource(R.string.tp_help_phone)
                    else stringResource(R.string.tp_help_computer),
                    color = Tp.MutedForeground.copy(alpha = 0.6f),
                    fontSize = 13.sp, lineHeight = 19.sp, textAlign = TextAlign.Center,
                    modifier = Modifier.widthIn(max = 520.dp).padding(24.dp),
                )
            }
        }
    }

    /** Live gesture log (GestureDebug): fingers on the pad now + the last touches. Takes no touches. */
    @Composable
    private fun GestureLogOverlay(modifier: Modifier) {
        val lines by com.shazan.airbridge.debug.GestureDebug.lines.collectAsState()
        val fingers by com.shazan.airbridge.debug.GestureDebug.fingers.collectAsState()
        Column(
            modifier.widthIn(max = 560.dp).clip(RoundedCornerShape(10.dp)).background(Color.Black.copy(alpha = 0.55f))
                .padding(horizontal = 10.dp, vertical = 6.dp),
        ) {
            Text("Gesture log · fingers now: $fingers · long-press Trackpad to hide", color = Tp.Accent, fontSize = 11.sp, lineHeight = 14.sp)
            for (l in lines.asReversed()) {
                Text(l, color = Tp.Foreground.copy(alpha = 0.9f), fontSize = 11.sp, lineHeight = 14.sp,
                    fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace)
            }
        }
    }

    @Composable
    private fun KeyboardPanel(active: PeerInfo?, modifier: Modifier, safe: WindowInsets) {
        // Background edge to edge (under the camera band too), keys only in the safe width.
        Column(modifier.background(Tp.KeyboardBg)) {
            RemoteKeyboard(
                controller = keyboard,
                platform = active?.platform ?: "macos",
                modifier = Modifier.fillMaxWidth().weight(1f).windowInsetsPadding(safe),
            )
        }
    }

    /** Full-screen Screen mode: a small translucent pill to bring the keyboard up or leave full screen. */
    @Composable
    private fun FullScreenPill(screenKeyboard: Boolean, vertical: Boolean, onKeyboard: () -> Unit, onHybrid: () -> Unit, onExit: () -> Unit, modifier: Modifier) {
        val content: @Composable () -> Unit = {
            IconButton(onClick = onHybrid, modifier = Modifier.size(40.dp)) {
                Icon(Icons.Default.TouchApp, contentDescription = stringResource(R.string.tp_layout_hybrid),
                    tint = Color.White.copy(alpha = 0.85f), modifier = Modifier.size(20.dp))
            }
            IconButton(onClick = onKeyboard, modifier = Modifier.size(40.dp)) {
                Icon(if (screenKeyboard) Icons.Default.KeyboardHide else Icons.Default.Keyboard,
                    contentDescription = stringResource(if (screenKeyboard) R.string.tp_hide_kb else R.string.tp_show_kb),
                    tint = Color.White.copy(alpha = 0.85f), modifier = Modifier.size(20.dp))
            }
            IconButton(onClick = onExit, modifier = Modifier.size(40.dp)) {
                Icon(Icons.Default.FullscreenExit, contentDescription = stringResource(R.string.tp_exit_full_screen),
                    tint = Color.White.copy(alpha = 0.85f), modifier = Modifier.size(20.dp))
            }
        }
        // Stands up in the side space when there is some, else lies along the top corner.
        val shape = modifier.clip(RoundedCornerShape(20.dp)).background(Color.Black.copy(alpha = 0.45f))
        if (vertical) Column(shape.padding(vertical = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) { content() }
        else Row(shape.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) { content() }
    }

    /** Above the trackpad in full screen with a trackpad: back to the shortcut rails, the keyboard, leave full screen. */
    @Composable
    private fun HybridBar(screenKeyboard: Boolean, onRails: () -> Unit, onKeyboard: () -> Unit, onExit: () -> Unit) {
        val button: @Composable (androidx.compose.ui.graphics.vector.ImageVector, String, Boolean, () -> Unit) -> Unit = { icon, label, on, click ->
            IconButton(onClick = click, modifier = Modifier.size(40.dp).clip(RoundedCornerShape(12.dp)).background(if (on) Tp.SurfaceHigh else Color.Transparent)) {
                Icon(icon, contentDescription = label, tint = Tp.Foreground.copy(alpha = 0.85f), modifier = Modifier.size(20.dp))
            }
        }
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(Tp.Surface).border(1.dp, Tp.SurfaceHigh, RoundedCornerShape(14.dp)),
            horizontalArrangement = Arrangement.SpaceEvenly, verticalAlignment = Alignment.CenterVertically,
        ) {
            button(Icons.Default.Dashboard, stringResource(R.string.tp_layout_rails), false, onRails)
            button(if (screenKeyboard) Icons.Default.KeyboardHide else Icons.Default.Keyboard,
                stringResource(if (screenKeyboard) R.string.tp_hide_kb else R.string.tp_show_kb), screenKeyboard, onKeyboard)
            button(Icons.Default.FullscreenExit, stringResource(R.string.tp_exit_full_screen), false, onExit)
        }
    }

    /** Non-blocking hint: only its own buttons take touches; the pad around it keeps working. */
    @Composable
    private fun OsGestureBanner(onOpenSettings: () -> Unit, onDontShowAgain: () -> Unit, onDismiss: () -> Unit) {
        Row(
            Modifier.widthIn(max = 620.dp).clip(RoundedCornerShape(Tp.Radius)).background(Tp.Surface)
                .border(1.dp, Tp.Border, RoundedCornerShape(Tp.Radius))
                .semantics(mergeDescendants = false) { liveRegion = LiveRegionMode.Polite }
                .padding(start = 14.dp, top = 8.dp, bottom = 8.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.Gesture, contentDescription = null, tint = Tp.Warning, modifier = Modifier.size(22.dp))
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f, fill = false)) {
                Text(
                    stringResource(R.string.tp_os_took_touch),
                    color = Tp.Foreground, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 18.sp,
                )
                Text(
                    stringResource(R.string.tp_os_took_touch_body),
                    color = Tp.MutedForeground, fontSize = 12.sp, lineHeight = 16.sp,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    BannerButton(stringResource(R.string.tp_open_settings), Tp.Accent, onOpenSettings)
                    BannerButton(stringResource(R.string.tp_dont_show), Tp.MutedForeground, onDontShowAgain)
                }
            }
            IconButton48(Icons.Default.Close, stringResource(R.string.dismiss), onDismiss)
        }
    }

    @Composable
    private fun BannerButton(label: String, color: Color, onClick: () -> Unit) {
        Box(
            Modifier.height(Tp.TouchTarget).clip(RoundedCornerShape(8.dp))
                .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 8.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(label, color = color, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
    }

    @Composable
    private fun StatusBanner(text: String, modifier: Modifier) {
        Row(
            modifier.clip(RoundedCornerShape(Tp.Radius)).background(Tp.Surface)
                .border(1.dp, Tp.SurfaceHigh, RoundedCornerShape(Tp.Radius))
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(9.dp).clip(CircleShape).background(Tp.Destructive))
            Spacer(Modifier.width(10.dp))
            Text(text, color = Tp.Foreground, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
    }

    @Composable
    private fun BusyBanner(holder: String) {
        Row(
            Modifier.clip(RoundedCornerShape(Tp.Radius)).background(Tp.Warning)
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.PanTool, contentDescription = null, tint = Tp.OnWarning, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(10.dp))
            Text(stringResource(R.string.tp_used_by, holder), color = Tp.OnWarning, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
    }

    @Composable
    private fun TopBar(
        modifier: Modifier,
        desktops: List<PeerInfo>,
        choices: List<TargetChoice>,
        screen: MirrorInfo?,
        active: PeerInfo?,
        wanted: String?,
        controlledBy: String?,
        mode: Mode,
        compact: Boolean,
        narrow: Boolean,
        natural: Boolean,
        firm: Boolean,
        screenKeyboard: Boolean,
        onChoose: (PeerInfo) -> Unit,
        onDisplay: (String) -> Unit,
        onMode: (Mode) -> Unit,
        onToggleStats: () -> Unit,
        onToggleGestureLog: () -> Unit,
        onToggleNatural: () -> Unit,
        onToggleFirm: () -> Unit,
        onToggleScreenKeyboard: () -> Unit,
        onToggleFull: () -> Unit,
        quality: MirrorQuality.Choice,
        displayHz: Int,
        onQuality: (MirrorQuality.Choice) -> Unit,
        onClose: () -> Unit,
    ) {
        Row(
            // Screen mode: a slimmer bar, so the mirrored picture gets the height.
            Modifier.fillMaxWidth().background(Tp.Background).then(modifier).height(if (mode == Mode.Screen) Tp.BarHeightScreen else Tp.BarHeight).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TargetChip(desktops, choices, screen, active, wanted, compact, narrow, onChoose, onDisplay, Modifier.weight(1f, fill = false))
            Spacer(Modifier.weight(0.01f))
            ModeSwitcher(mode, compact, onMode, onToggleStats, onToggleGestureLog)
            Spacer(Modifier.weight(0.01f))
            if (mode != Mode.Keyboard) ToggleButton(
                icon = Icons.Default.Compress, label = if (compact || mode == Mode.Screen) null else stringResource(R.string.tp_firm),
                on = firm, description = stringResource(R.string.tp_firm_desc), onClick = onToggleFirm,
            )
            when (mode) {
                Mode.Trackpad -> ToggleButton(
                    icon = Icons.Default.SwapVert, label = if (compact) null else stringResource(R.string.tp_natural),
                    on = natural, description = stringResource(R.string.tp_natural_desc), onClick = onToggleNatural,
                )
                // The keyboard lives on the shortcut rail (and on the full-screen pill), not here twice.
                Mode.Screen -> {
                    QualityButton(quality, displayHz, onQuality)
                    ToggleButton(
                        icon = Icons.Default.Fullscreen, label = null, on = false,
                        description = stringResource(R.string.tp_full_screen), onClick = onToggleFull,
                    )
                }
                Mode.Keyboard -> Unit
            }
            IconButton48(Icons.Default.Close, stringResource(R.string.tp_close), onClose)
        }
    }

    /** Resolution and frame rate for shown screens (MirrorQuality), in a small menu. */
    @Composable
    private fun QualityButton(quality: MirrorQuality.Choice, displayHz: Int, onQuality: (MirrorQuality.Choice) -> Unit) {
        var open by remember { mutableStateOf(false) }
        val res = stringResource(R.string.tp_resolution)
        val rate = stringResource(R.string.tp_frame_rate)
        val auto = stringResource(R.string.tp_auto)
        Box {
            ToggleButton(icon = Icons.Default.Tune, label = null, on = open, description = "$res, $rate", onClick = { open = true })
            DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = Tp.Surface) {
                @Composable
                fun Header(text: String) = Text(text, color = Tp.MutedForeground, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp))
                @Composable
                fun Item(text: String, on: Boolean, pick: () -> Unit) = DropdownMenuItem(
                    text = { Text(text, color = Tp.Foreground, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal) },
                    trailingIcon = if (on) { { Icon(Icons.Default.Check, contentDescription = stringResource(R.string.tp_selected), tint = Tp.Accent) } } else null,
                    onClick = { open = false; pick() },
                    modifier = Modifier.height(Tp.BarHeight),
                )
                Header(res)
                for (r in MirrorQuality.RESOLUTIONS) Item(if (r == "auto") auto else r, quality.resolution == r) { onQuality(quality.copy(resolution = r)) }
                HorizontalDivider(color = Tp.SurfaceHigh)
                Header(rate)
                for (f in MirrorQuality.RATES) Item(if (f == 0) "$auto (${MirrorQuality.fps(0, displayHz)} fps)" else "$f fps", quality.fps == f) { onQuality(quality.copy(fps = f)) }
            }
        }
    }

    /** One row of the device picker. */
    data class TargetChoice(val id: String, val name: String, val plat: String, val state: ChoiceState)
    enum class ChoiceState { READY, CONTROLLING_YOU, NEEDS_SERVICE, OFFLINE }

    private fun canDrive(p: PeerInfo) =
        p.platform in DESKTOPS || (p.platform == "android" && com.shazan.airbridge.connection.session.Protocol.CAP_TARGET in p.caps)

    /** Every paired computer and phone, with whether it can be driven right now (ready ones first). */
    private fun targetChoices(peers: List<PeerInfo>, paired: List<com.shazan.airbridge.connection.pairing.PairedPeer>, controlledBy: String?): List<TargetChoice> {
        val ready = peers.associateBy { it.id }
        return paired.filter { it.plat in DESKTOPS || it.plat == "android" }.map { p ->
            val r = ready[p.id]
            val state = when {
                r == null -> ChoiceState.OFFLINE
                p.id == controlledBy -> ChoiceState.CONTROLLING_YOU
                !canDrive(r) -> ChoiceState.NEEDS_SERVICE
                else -> ChoiceState.READY
            }
            TargetChoice(p.id, r?.name ?: p.name, p.plat, state)
        }.sortedBy { it.state.ordinal }
    }

    @Composable
    private fun TargetChip(
        desktops: List<PeerInfo>,
        choices: List<TargetChoice>,
        screen: MirrorInfo?,
        active: PeerInfo?,
        wanted: String?,
        compact: Boolean,
        narrow: Boolean,
        onChoose: (PeerInfo) -> Unit,
        onDisplay: (String) -> Unit,
        modifier: Modifier,
    ) {
        var menu by remember { mutableStateOf(false) }
        val chipDesc = stringResource(R.string.tp_chip_desc, active?.let { stringResource(R.string.tp_controlling, it.name) }
            ?: wanted?.let { stringResource(R.string.tp_not_connected_to, it) } ?: stringResource(R.string.tp_no_computer))
        Box(modifier) {
            Row(
                Modifier.height(Tp.TouchTarget).clip(RoundedCornerShape(Tp.Radius)).background(Tp.Surface)
                    // Always opens the picker: shows what can be controlled, even when there is one device.
                    .clickable(role = Role.DropdownList) { menu = true }
                    .semantics(mergeDescendants = true) {
                        contentDescription = chipDesc
                    }
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box {
                    Icon(
                        platformIcon(active?.platform), contentDescription = null,
                        tint = if (active != null) Tp.Foreground else Tp.MutedForeground, modifier = Modifier.size(22.dp),
                    )
                    Box(
                        Modifier.align(Alignment.BottomEnd).size(9.dp).clip(CircleShape).background(Tp.Background)
                            .padding(1.5.dp).clip(CircleShape)
                            .background(if (active != null) Tp.Accent else Tp.Destructive),
                    )
                }
                // Narrow (portrait phone): the icon and its status dot only; the name is in the menu.
                if (!narrow) Spacer(Modifier.width(10.dp))
                if (!narrow) Text(
                    active?.name ?: wanted ?: stringResource(R.string.tp_no_device),
                    color = if (active != null) Tp.Foreground else Tp.MutedForeground,
                    fontSize = 15.sp, fontWeight = FontWeight.Medium,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = if (compact) 120.dp else 260.dp),
                )
                Spacer(Modifier.width(4.dp))
                Icon(Icons.Default.ExpandMore, contentDescription = null, tint = Tp.MutedForeground, modifier = Modifier.size(20.dp))
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Tp.Surface) {
                if (choices.isEmpty()) DropdownMenuItem(
                    enabled = false,
                    text = { Text(stringResource(R.string.tp_none_paired), color = Tp.MutedForeground) },
                    onClick = {},
                )
                choices.forEach { c ->
                    val peer = desktops.firstOrNull { it.id == c.id }
                    val selectable = c.state == ChoiceState.READY && peer != null
                    DropdownMenuItem(
                        enabled = selectable,
                        leadingIcon = { Icon(platformIcon(c.plat), contentDescription = null, tint = if (selectable) Tp.Foreground else Tp.MutedForeground) },
                        text = {
                            Column {
                                Text(c.name, color = if (selectable) Tp.Foreground else Tp.MutedForeground,
                                    fontWeight = if (c.id == active?.id) FontWeight.SemiBold else FontWeight.Normal)
                                Text(
                                    when (c.state) {
                                        ChoiceState.READY -> platformLabel(c.plat)
                                        ChoiceState.CONTROLLING_YOU -> stringResource(R.string.tp_controlling_this)
                                        ChoiceState.NEEDS_SERVICE -> stringResource(R.string.tp_needs_service)
                                        ChoiceState.OFFLINE -> stringResource(R.string.tp_offline)
                                    },
                                    color = Tp.MutedForeground, fontSize = 12.sp,
                                )
                            }
                        },
                        trailingIcon = if (c.id == active?.id) {
                            { Icon(Icons.Default.Check, contentDescription = stringResource(R.string.tp_selected), tint = Tp.Accent) }
                        } else null,
                        onClick = { menu = false; peer?.let(onChoose) },
                        modifier = Modifier.height(Tp.BarHeight),
                    )
                    // The computer on screen has more than one display: they stand under it, numbered left to right.
                    if (c.id == active?.id) screen?.displays?.forEachIndexed { i, d ->
                        val on = d.id == screen.displayId
                        val size = "${d.w} × ${d.h}"
                        DropdownMenuItem(
                            leadingIcon = { Text("${i + 1}", color = Tp.MutedForeground, modifier = Modifier.padding(start = 8.dp)) },
                            text = {
                                Column {
                                    Text(d.name.ifEmpty { size }, color = Tp.Foreground, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal)
                                    if (d.name.isNotEmpty()) Text(size, color = Tp.MutedForeground, fontSize = 12.sp)
                                }
                            },
                            trailingIcon = if (on) {
                                { Icon(Icons.Default.Check, contentDescription = stringResource(R.string.tp_selected), tint = Tp.Accent) }
                            } else null,
                            onClick = { menu = false; onDisplay(d.id) },
                            modifier = Modifier.height(Tp.BarHeight),
                        )
                    }
                }
            }
        }
    }

    /** Segmented control; long-press on "Screen" toggles the stream stats, on "Trackpad" the gesture log. */
    @Composable
    private fun ModeSwitcher(mode: Mode, compact: Boolean, onMode: (Mode) -> Unit, onToggleStats: () -> Unit, onToggleGestureLog: () -> Unit) {
        Row(
            Modifier.height(Tp.TouchTarget).clip(RoundedCornerShape(Tp.Radius)).background(Tp.Surface).padding(3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Mode.entries.forEach { m ->
                val selected = m == mode
                val modeLabel = stringResource(m.labelRes)
                Row(
                    Modifier.fillMaxHeight().widthIn(min = Tp.TouchTarget)
                        .clip(RoundedCornerShape(Tp.Radius - 3.dp))
                        .background(if (selected) Tp.SurfaceHigh else Color.Transparent)
                        .combinedClickable(
                            role = Role.Tab,
                            onClick = { onMode(m) },
                            onLongClick = when (m) { Mode.Screen -> onToggleStats; Mode.Trackpad -> onToggleGestureLog; else -> null },
                        )
                        .semantics(mergeDescendants = true) { this.selected = selected; contentDescription = modeLabel }
                        .padding(horizontal = if (compact) 10.dp else 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.Center,
                ) {
                    Icon(m.icon, contentDescription = null, tint = if (selected) Tp.Foreground else Tp.MutedForeground, modifier = Modifier.size(20.dp))
                    if (!compact) {
                        Spacer(Modifier.width(8.dp))
                        Text(
                            modeLabel, fontSize = 14.sp,
                            color = if (selected) Tp.Foreground else Tp.MutedForeground,
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }

    @Composable
    private fun ToggleButton(icon: ImageVector, label: String?, on: Boolean, description: String, onClick: () -> Unit) {
        val stateDesc = stringResource(R.string.tp_toggle_desc, description, stringResource(if (on) R.string.tp_on else R.string.tp_off))
        Row(
            Modifier.height(Tp.TouchTarget).widthIn(min = Tp.TouchTarget).clip(RoundedCornerShape(Tp.Radius))
                .background(if (on) Tp.Accent.copy(alpha = 0.18f) else Tp.Surface)
                .clickable(role = Role.Switch, onClick = onClick)
                .semantics(mergeDescendants = true) { contentDescription = stateDesc }
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Icon(icon, contentDescription = null, tint = if (on) Tp.Accent else Tp.MutedForeground, modifier = Modifier.size(20.dp))
            if (label != null) {
                Spacer(Modifier.width(8.dp))
                Text(label, fontSize = 14.sp, color = if (on) Tp.Foreground else Tp.MutedForeground, fontWeight = FontWeight.Medium)
            }
        }
    }

    @Composable
    private fun IconButton48(icon: ImageVector, description: String, onClick: () -> Unit) {
        Box(
            Modifier.size(Tp.TouchTarget).clip(CircleShape).clickable(role = Role.Button, onClick = onClick)
                .semantics { contentDescription = description },
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = Tp.MutedForeground, modifier = Modifier.size(22.dp))
        }
    }

    private fun platformIcon(p: String?): ImageVector = when (p) {
        "macos" -> Icons.Default.LaptopMac
        "windows" -> Icons.Default.DesktopWindows
        "android" -> Icons.Default.PhoneAndroid
        else -> Icons.Default.Computer
    }

    private fun platformLabel(p: String) = when (p) {
        "macos" -> "Mac"; "windows" -> "Windows"; "linux" -> "Linux"; "android" -> "Android phone"; else -> p
    }
}
