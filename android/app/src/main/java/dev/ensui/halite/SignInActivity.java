package dev.ensui.halite;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * Receives the App Link Halite ID sends the browser back to after signing in
 * (https://halite-id.ensui.dev/app/callback?code=…&state=…), hands the URL to Rust and
 * brings the app back. It shows nothing. Only a link carrying the waiting sign-in's state
 * is handed over (another app can't use up the sign-in with a forged link); Rust then checks
 * the answer fully (state, PKCE). A link that arrives when no sign-in is waiting is ignored.
 */
public final class SignInActivity extends Activity {
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        deliver(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        deliver(intent);
    }

    private void deliver(Intent intent) {
        android.net.Uri data = intent == null ? null : intent.getData();
        String url = data == null ? null : data.toString();
        String state = null;
        try {
            state = data == null ? null : data.getQueryParameter("state");
        } catch (UnsupportedOperationException e) {
            // Not a hierarchical URI: not Halite ID's answer.
        }
        long id = Bridge.takeSignInId(state);
        if (url != null && id != 0) {
            Bridge.signInResult(id, url);
        }
        // Back to the app's own task (brought to the front, not started again).
        Intent app = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (app != null) {
            app.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(app);
        }
        finish();
    }
}
