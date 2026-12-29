package app.fourify.player;

import com.google.androidgamesdk.GameActivity;

/**
 * Fourify's window. GameActivity loads librustify.so, the library named in AndroidManifest.xml,
 * and runs {@code android_main} in it (crates/rustify/src/android.rs): all of the app is there.
 */
public class MainActivity extends GameActivity {}
