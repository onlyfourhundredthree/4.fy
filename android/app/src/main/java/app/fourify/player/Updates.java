package app.fourify.player;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;

import androidx.core.content.FileProvider;

import java.io.File;

/**
 * Hands a new APK of Fourify to the installer of Android. The updater in Rust downloaded it from
 * the release on GitHub and checked it against SHA256SUMS.txt (crates/rustify/src/updater.rs).
 *
 * <p>The installer asks first. The first time, it also asks to let Fourify install apps, in the
 * settings of the phone. Then it ends Fourify, installs the new version over it, with the same
 * key and data, and offers to open it.
 */
final class Updates {
    private Updates() {}

    /** Called from Rust. False when Android has nothing to open the APK with. */
    static boolean install(Context context, String path) {
        try {
            Uri apk = FileProvider.getUriForFile(context, context.getPackageName() + ".updates", new File(path));
            Intent intent = new Intent(Intent.ACTION_VIEW)
                    .setDataAndType(apk, "application/vnd.android.package-archive")
                    // The context is the application, which is no activity.
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
            context.startActivity(intent);
            return true;
        } catch (RuntimeException e) {
            // No installer, or a path outside res/xml/updates.xml.
            return false;
        }
    }
}
