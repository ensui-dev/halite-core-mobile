package dev.ensui.halite;

import android.app.NativeActivity;
import android.content.Intent;

/**
 * The app's activity: NativeActivity (which loads libhalite_app.so) plus the one thing it
 * can't do itself, receiving results from the system's file picker.
 */
public class HaliteActivity extends NativeActivity {
    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        Bridge.onActivityResult(this, requestCode, resultCode, data);
    }
}
