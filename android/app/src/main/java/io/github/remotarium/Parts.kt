package io.github.remotarium

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog

private val Round = RoundedCornerShape(8.dp)

@Composable
fun Glyph(icon: String, color: Color) {
    // Only decoration. The text beside it says what it is.
    Text(icon, Modifier.width(32.dp).clearAndSetSemantics {}, color, fontSize = 22.sp, fontFamily = Icons)
}

/** One line that can be chosen by arrow keys, by touch or by mouse. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Line(
    title: String,
    modifier: Modifier = Modifier,
    icon: String? = null,
    below: String? = null,
    end: String? = null,
    progress: Float? = null,
    selected: Boolean = false,
    danger: Boolean = false,
    enabled: Boolean = true,
    onMenu: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var focused by remember { mutableStateOf(false) }
    val held = remember { booleanArrayOf(false) }
    val touch = LocalInputModeManager.current.inputMode == InputMode.Touch
    val back = when {
        focused -> colors.primary
        selected -> colors.primaryContainer
        else -> Color.Transparent
    }
    val front = when {
        focused -> colors.onPrimary
        danger -> colors.error
        else -> colors.onBackground
    }
    val quiet = if (focused) colors.onPrimary else colors.onSurfaceVariant
    Row(
        modifier
            .fillMaxWidth()
            .clip(Round)
            .background(back)
            .onFocusChanged { focused = it.isFocused; if (!it.isFocused) held[0] = false }
            .onPreviewKeyEvent { e ->
                // Opens when the key goes up. Otherwise the menu itself would get that press.
                val ok = e.key == Key.DirectionCenter || e.key == Key.Enter || e.key == Key.NumPadEnter
                when {
                    onMenu == null -> false
                    e.key == Key.Menu -> {
                        if (e.type == KeyEventType.KeyUp) onMenu()
                        true
                    }
                    ok && e.type == KeyEventType.KeyDown && e.nativeKeyEvent.repeatCount > 0 -> {
                        held[0] = true
                        true
                    }
                    ok && e.type == KeyEventType.KeyUp && held[0] -> {
                        held[0] = false
                        onMenu()
                        true
                    }
                    else -> false
                }
            }
            .combinedClickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = if (touch) ripple() else null,
                enabled = enabled,
                role = Role.Button,
                onLongClickLabel = if (onMenu != null) "More" else null,
                onLongClick = onMenu,
                onClick = onClick,
            )
            .heightIn(min = 52.dp)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) Glyph(icon, if (focused) colors.onPrimary else colors.primary)
        Column(Modifier.weight(1f)) {
            val shown = if (enabled) front else quiet
            Text(title, color = shown, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            if (below != null) {
                Text(below, color = quiet, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
            }
            if (progress != null) {
                Spacer(Modifier.height(5.dp))
                Box(Modifier.fillMaxWidth().height(4.dp).clip(Round).background(quiet.copy(alpha = 0.3f))) {
                    Box(Modifier.fillMaxWidth(progress.coerceIn(0f, 1f)).height(4.dp).background(if (focused) colors.onPrimary else colors.primary))
                }
            }
        }
        if (end != null) {
            Text(end, Modifier.padding(start = 12.dp), quiet, maxLines = 1, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

class Choice(val text: String, val danger: Boolean = false, val enabled: Boolean = true, val act: () -> Unit)

/** A question or a menu. The first choice has the focus, so put the harmless one there. */
@Composable
fun Ask(
    title: String,
    text: String? = null,
    choices: List<Choice>,
    onClose: () -> Unit,
    content: (@Composable () -> Unit)? = null,
) {
    val first = remember { FocusRequester() }
    Dialog(onClose) {
        Column(
            Modifier
                .widthIn(max = 460.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(MaterialTheme.colorScheme.surface)
                .verticalScroll(rememberScrollState())
                .padding(20.dp),
            Arrangement.spacedBy(4.dp),
        ) {
            Text(title, style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.onSurface)
            if (text != null) {
                Text(text, Modifier.padding(vertical = 8.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)
            }
            content?.invoke()
            choices.forEachIndexed { i, c ->
                val here = if (i == 0 && content == null) Modifier.focusRequester(first) else Modifier
                Line(c.text, here, danger = c.danger, enabled = c.enabled, onClick = c.act)
            }
        }
        if (content == null) LaunchedEffect(Unit) { runCatching { first.requestFocus() } }
    }
}

/** Something to say, and one thing to do about it. */
@Composable
fun Notice(text: String, button: String, modifier: Modifier = Modifier, focus: FocusRequester? = null, onClick: () -> Unit) {
    Column(modifier.padding(16.dp).widthIn(max = 460.dp), Arrangement.spacedBy(12.dp)) {
        Text(text, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onBackground)
        Line(button, if (focus != null) Modifier.focusRequester(focus) else Modifier, selected = true, onClick = onClick)
    }
}
