package com.shazan.airbridge.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.ui.res.stringResource
import com.shazan.airbridge.R
import com.shazan.airbridge.ui.theme.AirBridgeTheme

/** Quit from the notification asks first: one tap there closed AirBridge for good, with nothing on screen to say so. */
class QuitConfirmActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            AirBridgeTheme {
                AlertDialog(
                    onDismissRequest = { finish() },
                    title = { Text(stringResource(R.string.quit_confirm_title)) },
                    text = { Text(stringResource(R.string.quit_confirm_body)) },
                    confirmButton = { TextButton(onClick = { AppQuit.quit(this); finishAndRemoveTask() }) { Text(stringResource(R.string.svc_quit)) } },
                    dismissButton = { TextButton(onClick = { finish() }) { Text(stringResource(R.string.cancel)) } },
                )
            }
        }
    }
}
