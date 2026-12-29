package app.fourify.player;

import android.os.Process;
import com.google.androidgamesdk.GameActivity;

/**
 * Fourify's window. GameActivity loads librustify.so, the library named in AndroidManifest.xml,
 * and runs {@code android_main} in it (crates/rustify/src/android.rs): all of the app is there.
 */
public class MainActivity extends GameActivity {
    @Override
    protected void onResume() {
        super.onResume();
        PlaybackService.resumed(this);
    }

    /**
     * The window goes for good: Fourify was swiped away, or Android ends it. GameActivity would
     * wait here until the Rust side is over, and that lives as long as the process, so the process
     * ends here. Android ended it on a swipe anyway until the playback service kept it on.
     */
    @Override
    protected void onDestroy() {
        Process.killProcess(Process.myPid());
        super.onDestroy();
    }
}
