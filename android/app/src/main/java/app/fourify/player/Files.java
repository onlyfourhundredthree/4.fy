package app.fourify.player;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import androidx.core.content.FileProvider;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;

/**
 * Files through Android, for crates/rustify/src/android.rs: its chooser, for songs to add and for
 * the cover of a playlist; the Music folder of the phone, for downloaded songs; the Pictures
 * folder, for the cards of share.rs; and the share menu, for a card to send and for a link of
 * compare.rs.
 */
final class Files {
    // What Rust asks for, numbered as Pick in android.rs.
    private static final int SONGS = 1;
    private static final int IMAGE = 2;
    /** The request codes of the chooser, one for each of them. */
    private static final int REQUEST = 0x4600;
    /** Where downloaded songs go, as offline::PHONE_FOLDER says. */
    private static final String MUSIC = Environment.DIRECTORY_MUSIC + "/Fourify";
    /** Where saved cards go, as share::PHONE_PICTURES says. */
    private static final String PICTURES = Environment.DIRECTORY_PICTURES + "/Fourify";

    /** The pick that the chooser is open for. */
    private static volatile long waiting;

    private Files() {}

    /**
     * Opens the chooser over the window. Rust waits on another thread for {@link #picked}, which
     * comes once the chooser closes. False when there is no window.
     */
    static boolean pick(int what, long id) {
        MainActivity activity = MainActivity.current;
        if (activity == null) {
            return false;
        }
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        if (what == SONGS) {
            intent.setType("audio/*");
            // Some phones call Ogg files no audio.
            intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"audio/*", "application/ogg"});
            intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        } else {
            intent.setType("image/*");
        }
        waiting = id;
        activity.runOnUiThread(() -> {
            try {
                activity.startActivityForResult(intent, REQUEST + what);
            } catch (ActivityNotFoundException | IllegalStateException e) {
                picked(id, new String[0]);
            }
        });
        return true;
    }

    /**
     * What the chooser gave, from MainActivity. The files are copied for Rust on a thread of their
     * own, as a long song would hold up the window. False when it was not the chooser.
     */
    static boolean result(Context context, int requestCode, int resultCode, Intent data) {
        if (requestCode != REQUEST + SONGS && requestCode != REQUEST + IMAGE) {
            return false;
        }
        long id = waiting;
        List<Uri> uris = new ArrayList<>();
        if (resultCode == Activity.RESULT_OK && data != null) {
            ClipData clip = data.getClipData();
            if (clip != null) {
                for (int i = 0; i < clip.getItemCount(); i++) {
                    Uri uri = clip.getItemAt(i).getUri();
                    if (uri != null) {
                        uris.add(uri);
                    }
                }
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
        }
        Context app = context.getApplicationContext();
        new Thread(() -> picked(id, copies(app, uris)), "Fourify files").start();
        return true;
    }

    /**
     * Copies what was picked into the cache, each file into a folder of its own, so that two of
     * the same name both keep it. Rust copies them on into Fourify; the ones of the pick before
     * go now.
     */
    private static String[] copies(Context context, List<Uri> uris) {
        File dir = new File(context.getCacheDir(), "picked");
        remove(dir);
        List<String> paths = new ArrayList<>();
        ContentResolver resolver = context.getContentResolver();
        for (int i = 0; i < uris.size(); i++) {
            Uri uri = uris.get(i);
            File folder = new File(dir, Integer.toString(i));
            if (!folder.mkdirs()) {
                continue;
            }
            File file = new File(folder, name(resolver, uri));
            try (InputStream in = resolver.openInputStream(uri)) {
                if (in == null) {
                    continue;
                }
                try (OutputStream out = new FileOutputStream(file)) {
                    copy(in, out);
                }
                paths.add(file.getPath());
            } catch (IOException | RuntimeException e) {
                file.delete();
            }
        }
        return paths.toArray(new String[0]);
    }

    /** The name of the file, which Fourify shows for a song without tags and reads the type from. */
    private static String name(ContentResolver resolver, Uri uri) {
        String name = null;
        try (Cursor cursor = resolver.query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                name = cursor.getString(0);
            }
        } catch (RuntimeException e) {
            // The name is made up below.
        }
        if (name != null) {
            name = name.replace('/', '_').replace('\u0000', '_').trim();
        }
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..")) {
            name = "file";
        }
        if (name.indexOf('.') < 0) {
            String type = resolver.getType(uri);
            String extension = type == null ? null : MimeTypeMap.getSingleton().getExtensionFromMimeType(type);
            if (extension != null) {
                name = name + "." + extension;
            }
        }
        return name;
    }

    private static void remove(File file) {
        File[] inside = file.listFiles();
        if (inside != null) {
            for (File each : inside) {
                remove(each);
            }
        }
        file.delete();
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        byte[] buffer = new byte[64 * 1024];
        int read;
        while ((read = in.read(buffer)) > 0) {
            out.write(buffer, 0, read);
        }
    }

    /**
     * Puts the song at {@code path} in Music/Fourify on the phone, where music players and the
     * files app find it.
     */
    static boolean save(Context context, String path, String name, String mime) {
        Uri songs = MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY);
        return put(context, songs, MUSIC, path, name, mime);
    }

    /** Puts the card at {@code path} in Pictures/Fourify, where the gallery shows it. */
    static boolean savePicture(Context context, String path, String name) {
        Uri pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY);
        return put(context, pictures, PICTURES, path, name, "image/png");
    }

    /**
     * Opens the share menu over the window for the card at {@code path}, which is in the folder
     * that res/xml/updates.xml lets other apps read. The app picked in the menu may read the
     * card, and only that file. False when the file is elsewhere.
     */
    static boolean share(Context context, String path, String title) {
        Uri card;
        try {
            card = FileProvider.getUriForFile(context, context.getPackageName() + ".updates", new File(path));
        } catch (RuntimeException e) {
            return false;
        }
        Intent send = new Intent(Intent.ACTION_SEND)
                .setType("image/png")
                .putExtra(Intent.EXTRA_STREAM, card)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        // The menu shows the card from it, and passes the right to read it on.
        send.setClipData(ClipData.newRawUri("", card));
        return open(context, Intent.createChooser(send, title));
    }

    /** Opens the share menu over the window for {@code text}, a link of stats to compare with. */
    static boolean shareText(Context context, String text, String title) {
        Intent send = new Intent(Intent.ACTION_SEND)
                .setType("text/plain")
                .putExtra(Intent.EXTRA_TEXT, text);
        return open(context, Intent.createChooser(send, title));
    }

    /** Opens {@code menu} over the window, or from the app when there is none. */
    private static boolean open(Context context, Intent menu) {
        MainActivity activity = MainActivity.current;
        if (activity == null) {
            try {
                // The context is the application, which is no activity.
                context.startActivity(menu.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                return true;
            } catch (RuntimeException e) {
                return false;
            }
        }
        activity.runOnUiThread(() -> {
            try {
                activity.startActivity(menu);
            } catch (RuntimeException e) {
                // The window went meanwhile.
            }
        });
        return true;
    }

    /**
     * Puts the file at {@code path} into {@code collection} of MediaStore, in {@code folder}.
     * Android needs no permission for files an app adds there itself. A name that is taken gets
     * a number from Android.
     */
    private static boolean put(Context context, Uri collection, String folder, String path, String name, String mime) {
        ContentResolver resolver = context.getContentResolver();
        ContentValues values = new ContentValues();
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
        values.put(MediaStore.MediaColumns.MIME_TYPE, mime);
        values.put(MediaStore.MediaColumns.RELATIVE_PATH, folder);
        // Other apps see it only once it is whole.
        values.put(MediaStore.MediaColumns.IS_PENDING, 1);
        Uri uri = null;
        try {
            uri = resolver.insert(collection, values);
            if (uri == null) {
                return false;
            }
            try (InputStream in = new FileInputStream(path); OutputStream out = resolver.openOutputStream(uri)) {
                if (out == null) {
                    throw new IOException("no stream for " + uri);
                }
                copy(in, out);
            }
            values.clear();
            values.put(MediaStore.MediaColumns.IS_PENDING, 0);
            resolver.update(uri, values, null, null);
            return true;
        } catch (IOException | RuntimeException e) {
            if (uri != null) {
                try {
                    resolver.delete(uri, null, null);
                } catch (RuntimeException ignored) {
                    // Android removes a pending file itself after a while.
                }
            }
            return false;
        }
    }

    /** crates/rustify/src/android.rs */
    private static native void picked(long id, String[] paths);
}
