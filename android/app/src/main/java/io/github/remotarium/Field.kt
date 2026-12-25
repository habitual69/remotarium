package io.github.remotarium

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.OutlinedTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp

/**
 * One line of text, which has the focus from the start. A text field keeps the arrow keys to
 * itself, so with a remote control one could never leave it: here down and Done lead to the
 * button below.
 */
@Composable
fun Field(text: String, selected: Int = 0, secret: Boolean = false, onChange: (String) -> Unit) {
    var value by remember { mutableStateOf(TextFieldValue(text)) }
    val focus = remember { FocusRequester() }
    val manager = LocalFocusManager.current
    OutlinedTextField(
        value,
        { value = it; onChange(it.text) },
        Modifier.fillMaxWidth().padding(vertical = 8.dp).focusRequester(focus).onPreviewKeyEvent { e ->
            (e.key == Key.DirectionDown) && (e.type != KeyEventType.KeyDown || manager.moveFocus(FocusDirection.Down))
        },
        singleLine = true,
        visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = KeyboardOptions(
            keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text,
            autoCorrectEnabled = false,
            imeAction = ImeAction.Done,
        ),
        keyboardActions = KeyboardActions(onDone = { manager.moveFocus(FocusDirection.Down) }),
    )
    LaunchedEffect(Unit) {
        runCatching { focus.requestFocus() }
        // Only now, because getting the focus puts the cursor somewhere itself.
        value = value.copy(selection = TextRange(0, selected))
    }
}
