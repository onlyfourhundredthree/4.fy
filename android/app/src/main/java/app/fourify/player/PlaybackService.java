package app.fourify.player;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;

/**
 * Keeps Fourify playing behind other apps and with the screen off, and shows the song that plays
 * in a notification, on the lock screen and to headsets and cars, with buttons for the player.
 *
 * <p>The player is in Rust. crates/rustify/src/media.rs tells {@link #show} what plays and
 * {@link #hide} when nothing does, and gets the buttons through {@link #command}. The service runs
 * in front while there is a song, paused or not: Android lets an app in the background start no
 * such service, so it is not to end at a pause and be needed again at the next play.
 *
 * <p>While the song plays, it has the sound of the phone, the audio focus of Android. A call, or
 * an app that wants the sound for a moment, pauses it, and it plays on after that. An app that
 * plays music of its own pauses it for good. A notification or the voice of a map mostly only make
 * it quieter, which Android does by itself. When headphones come out, or Bluetooth goes, it pauses
 * before the phone's speaker plays it.
 */
public class PlaybackService extends Service {
    /** What a button asks of the player. media.rs has the same numbers. */
    static final int PLAY = 1, PAUSE = 2, NEXT = 3, PREVIOUS = 4, SEEK = 5;
    /** The sound is back after a call, say. The player stays quiet if the music moved meanwhile. */
    static final int RESUME = 6;

    static {
        // GameActivity has loaded the library already. This ties command() to it all the same.
        System.loadLibrary("rustify");
    }

    /** Hands a button to the player in Rust. {@code arg} is where to seek to, in milliseconds. */
    static native void command(int what, long arg);

    private static final String TAG = "Fourify";
    private static final String CHANNEL = "playback";
    private static final int NOTIFICATION = 1;
    private static final String PRESS = "app.fourify.player.PRESS";
    private static final String WHAT = "what";
    /** The phone may sleep after this, should the wake lock not be let go. Every song renews it. */
    private static final long AWAKE_MS = 30 * 60 * 1000L;
    /** A larger cover is made smaller: the notification and the lock screen need no more. */
    private static final int COVER = 640;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    // These three only on the main thread.
    /** The song as Rust told it last, or null when nothing plays. */
    private static Song song;
    /** The service, from its start to its end. */
    private static PlaybackService running;
    /** Android was asked to start the service and has not yet. */
    private static boolean starting;

    private MediaSession session;
    private PowerManager.WakeLock awake;
    /** The notification is up, and Android counts the service as in front. */
    private boolean inFront;
    /** The last start, which stopSelf has to be the end of. */
    private int lastStart;

    private AudioManager audio;
    private AudioFocusRequest focus;
    /** Android has the request for the sound, given or taken away only for now. */
    private boolean held;
    /** Taken away for now, by a call, say. */
    private boolean lostForNow;
    /** The song was paused for that, and plays on when it is over. */
    private boolean resumeOnGain;
    /** {@link #noisy} is registered. */
    private boolean listening;
    /** The sound is about to come out of the phone's speaker: headphones came out. */
    private final BroadcastReceiver noisy = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                resumeOnGain = false;
                command(PAUSE, 0);
            }
        }
    };

    /** A song as Rust told it, with where it was at {@code at} on the clock of the phone. */
    private static final class Song {
        final String title, artist, album;
        final long durationMs, positionMs, at;
        /** How fast it goes on from there. 1 is the song as it was made. */
        final float speed;
        final boolean playing;
        final Bitmap cover;

        Song(String title, String artist, String album, long durationMs, long positionMs, long at,
                float speed, boolean playing, Bitmap cover) {
            this.title = title;
            this.artist = artist;
            this.album = album;
            this.durationMs = durationMs;
            this.positionMs = positionMs;
            this.at = at;
            this.speed = speed;
            this.playing = playing;
            this.cover = cover;
        }
    }

    /**
     * Shows the song that plays. Rust calls it on its own thread. {@code cover} is the picture as
     * a file: null keeps the one shown, and an empty one takes it away.
     */
    static void show(Context context, String title, String artist, String album, long durationMs,
            long positionMs, float speed, boolean playing, byte[] cover) {
        Context app = context.getApplicationContext();
        long at = SystemClock.elapsedRealtime();
        boolean same = cover == null;
        Bitmap picture = same || cover.length == 0 ? null : decode(cover);
        MAIN.post(() -> {
            Bitmap shown = same && song != null ? song.cover : picture;
            song = new Song(title, artist, album, durationMs, positionMs, at, speed, playing, shown);
            if (running != null) {
                running.update();
            } else {
                start(app);
            }
        });
    }

    /** Nothing plays any more. Rust calls it on its own thread. */
    static void hide() {
        MAIN.post(() -> {
            song = null;
            if (running != null) {
                running.end();
            }
        });
    }

    /** Fourify is in front again, where Android lets it start the service it refused before. */
    static void resumed(Context context) {
        if (song != null && running == null) {
            start(context.getApplicationContext());
        }
    }

    private static void start(Context app) {
        if (starting) {
            return;
        }
        starting = true;
        try {
            app.startForegroundService(new Intent(app, PlaybackService.class));
        } catch (RuntimeException e) {
            // Android 12 and later refuse it to an app in the background. resumed() tries again.
            starting = false;
            Log.w(TAG, "the playback service did not start", e);
        }
    }

    private static Bitmap decode(byte[] bytes) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, bounds);
        int side = Math.max(bounds.outWidth, bounds.outHeight);
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = 1;
        while (side / (options.inSampleSize * 2) >= COVER) {
            options.inSampleSize *= 2;
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
    }

    @Override
    public void onCreate() {
        super.onCreate();
        running = this;
        NotificationChannel channel = new NotificationChannel(
                CHANNEL, getString(R.string.now_playing), NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        getSystemService(NotificationManager.class).createNotificationChannel(channel);
        session = new MediaSession(this, "Fourify");
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                press(PLAY, 0);
            }

            @Override
            public void onPause() {
                press(PAUSE, 0);
            }

            @Override
            public void onStop() {
                press(PAUSE, 0);
            }

            @Override
            public void onSkipToNext() {
                press(NEXT, 0);
            }

            @Override
            public void onSkipToPrevious() {
                press(PREVIOUS, 0);
            }

            @Override
            public void onSeekTo(long positionMs) {
                press(SEEK, positionMs);
            }
        });
        session.setSessionActivity(openApp());
        session.setActive(true);
        awake = getSystemService(PowerManager.class)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Fourify:playback");
        awake.setReferenceCounted(false);
        audio = getSystemService(AudioManager.class);
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build())
                .setOnAudioFocusChangeListener(this::focusChanged, MAIN)
                .build();
    }

    /** A button that someone pressed. A pause of theirs stays, after a call too. */
    private void press(int what, long arg) {
        if (what == PAUSE) {
            resumeOnGain = false;
        }
        command(what, arg);
    }

    private void focusChanged(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                lostForNow = false;
                if (resumeOnGain) {
                    resumeOnGain = false;
                    command(RESUME, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                lostForNow = true;
                if (song != null && song.playing) {
                    resumeOnGain = true;
                    command(PAUSE, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                // Another app plays now, and the sound does not come back by itself.
                held = false;
                lostForNow = false;
                resumeOnGain = false;
                audio.abandonAudioFocusRequest(focus);
                command(PAUSE, 0);
                break;
            default:
                // AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK: Android makes the song quieter by itself.
                break;
        }
    }

    /** Asks Android for the sound when the song plays, and gives it back at a pause. */
    private void sound(boolean playing) {
        if (playing) {
            if (!held || lostForNow) {
                held = audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
                lostForNow = false;
                if (!held) {
                    // In a call, say. A press plays it again once that is over.
                    resumeOnGain = false;
                    command(PAUSE, 0);
                }
            }
        } else if (held && !resumeOnGain) {
            audio.abandonAudioFocusRequest(focus);
            held = false;
        }
    }

    /** Listens for headphones that come out while the song plays. */
    private void listen(boolean playing) {
        if (playing && !listening) {
            IntentFilter filter = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
            // Only Android sends it, and it reaches a receiver that is not exported all the same.
            if (Build.VERSION.SDK_INT >= 33) {
                registerReceiver(noisy, filter, RECEIVER_NOT_EXPORTED);
            } else {
                registerReceiver(noisy, filter);
            }
            listening = true;
        } else if (!playing && listening) {
            unregisterReceiver(noisy);
            listening = false;
        }
    }

    /** Lets go of what the song needed while it played. */
    private void quiet() {
        if (awake.isHeld()) {
            awake.release();
        }
        listen(false);
        audio.abandonAudioFocusRequest(focus);
        held = false;
        lostForNow = false;
        resumeOnGain = false;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        starting = false;
        running = this;
        lastStart = startId;
        if (intent != null && PRESS.equals(intent.getAction())) {
            press(intent.getIntExtra(WHAT, 0), 0);
        }
        if (song != null) {
            update();
        } else {
            // A service started to be in front has to get there, even one that ends at once.
            if (!inFront) {
                front(new Notification.Builder(this, CHANNEL)
                        .setSmallIcon(R.drawable.ic_notification)
                        .build());
            }
            end();
        }
        return START_NOT_STICKY;
    }

    /** Shows the song in the media session and the notification. */
    private void update() {
        Song s = song;
        MediaMetadata.Builder meta = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, s.title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, s.artist)
                .putString(MediaMetadata.METADATA_KEY_ALBUM, s.album)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, s.durationMs);
        if (s.cover != null) {
            meta.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, s.cover);
        }
        session.setMetadata(meta.build());
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                        | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP
                        | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                        | PlaybackState.ACTION_SEEK_TO)
                .setState(s.playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                        s.positionMs, s.playing ? s.speed : 0f, s.at)
                .build());
        Notification notification = notification(s);
        if (inFront) {
            getSystemService(NotificationManager.class).notify(NOTIFICATION, notification);
        } else if (!front(notification)) {
            end();
            return;
        }
        if (s.playing) {
            awake.acquire(AWAKE_MS);
        } else if (awake.isHeld()) {
            awake.release();
        }
        sound(s.playing);
        listen(s.playing);
    }

    /** Puts the service in front with its notification, which Android may refuse in the background. */
    private boolean front(Notification notification) {
        try {
            startForeground(NOTIFICATION, notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
            inFront = true;
        } catch (RuntimeException e) {
            Log.w(TAG, "the playback service could not come to the front", e);
        }
        return inFront;
    }

    /**
     * The buttons are those of Android 10 to 12. Later ones draw their own from the actions of the
     * media session, with a bar to seek.
     */
    private Notification notification(Song s) {
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_notification)
                .setLargeIcon(s.cover)
                .setContentTitle(s.title)
                .setContentText(s.artist)
                .setContentIntent(openApp())
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setCategory(Notification.CATEGORY_TRANSPORT)
                .setShowWhen(false)
                .setOnlyAlertOnce(true)
                .addAction(button(R.drawable.ic_previous, R.string.previous, PREVIOUS))
                .addAction(s.playing
                        ? button(R.drawable.ic_pause, R.string.pause, PAUSE)
                        : button(R.drawable.ic_play, R.string.play, PLAY))
                .addAction(button(R.drawable.ic_next, R.string.next, NEXT))
                .setStyle(new Notification.MediaStyle()
                        .setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(0, 1, 2))
                .build();
    }

    private Notification.Action button(int icon, int label, int what) {
        Intent press = new Intent(this, PlaybackService.class).setAction(PRESS).putExtra(WHAT, what);
        PendingIntent pending = PendingIntent.getService(
                this, what, press, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Action.Builder(
                Icon.createWithResource(this, icon), getString(label), pending).build();
    }

    /** Brings Fourify to the front, for a press on the notification. */
    private PendingIntent openApp() {
        Intent open = new Intent(this, MainActivity.class)
                .setAction(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
        return PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE);
    }

    /** Takes the notification away and ends the service, unless it was started again since. */
    private void end() {
        quiet();
        stopForeground(STOP_FOREGROUND_REMOVE);
        inFront = false;
        if (running == this) {
            running = null;
        }
        stopSelf(lastStart);
    }

    @Override
    public void onDestroy() {
        quiet();
        session.release();
        if (running == this) {
            running = null;
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
