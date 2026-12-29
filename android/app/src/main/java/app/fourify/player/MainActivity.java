package app.fourify.player;

import android.content.Intent;
import android.os.Bundle;
import android.os.Process;
import com.google.androidgamesdk.GameActivity;

/**
 * Fourify's window. GameActivity loads librustify.so, the library named in AndroidManifest.xml,
 * and runs {@code android_main} in it (crates/rustify/src/android.rs): all of the app is there.
 */
public class MainActivity extends GameActivity {
    /** Longer is no link: the rest of a long text is left out. */
    private static final int MOST = 4096;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // It loads librustify.so, which link() is in.
        super.onCreate(savedInstanceState);
        // A share or a link that started Fourify. Not again when Android makes the window anew
        // from what it kept, or when it comes back from the recent apps.
        Intent intent = getIntent();
        boolean again = savedInstanceState != null
                || intent != null && (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (!again) {
            shared(intent);
        }
    }

    /** A share or a link while Fourify is open: the window stays, singleTask in the manifest. */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        shared(intent);
    }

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

    /**
     * Gives Rust what an app shared with Fourify (Share), or the link of Spotify that Android
     * opened it with. Rust finds the link in it and opens its page.
     */
    private static void shared(Intent intent) {
        if (intent == null) {
            return;
        }
        String text = null;
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            CharSequence sent = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            if (sent != null) {
                text = sent.toString();
            }
        } else if (Intent.ACTION_VIEW.equals(intent.getAction())) {
            text = intent.getDataString();
        }
        if (text == null) {
            return;
        }
        if (text.length() > MOST) {
            text = text.substring(0, MOST);
        }
        try {
            link(text);
        } catch (UnsatisfiedLinkError e) {
            // librustify.so did not load, and GameActivity has said so.
        }
    }

    /** crates/rustify/src/android.rs */
    private static native void link(String text);
}
