package com.mochy.media;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.provider.Settings;
import android.media.MediaMetadata;
import android.media.MediaMetadataRetriever;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.net.wifi.WifiManager;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import org.json.JSONObject;

// the media notification and lock screen controls: it reads what the rust app says is playing and sends the button presses back
public class MediaService extends Service {
    private static final String CHANNEL = "mochy_playback";
    private static final int NOTIFICATION_ID = 7;
    private static final String ACTION_PREFIX = "com.mochy.media.";

    private MediaSession session;
    private NotificationManager notifications;
    private Handler handler;
    private File dir;
    private String lastRaw = "";
    private long commandCounter = 0;

    // what's showing now
    private String state = "stopped";
    private String title = "";
    private String artist = "";
    private String album = "";
    private long durationMs = 0;
    private long positionMs = 0;
    private boolean liked = false;
    private Bitmap art = null;
    private String artKey = "";

    // the floating mini player over other apps, switched on in settings
    private MiniOverlay overlay;
    private boolean mini = false;
    private boolean askedOverlay = false;

    // held while a song plays, so the phone doesn't sleep the cpu and the wifi under the music
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;

    private final Runnable poll = new Runnable() {
        @Override
        public void run() {
            try {
                refresh();
            } catch (Throwable ignored) {
            }
            try {
                updateOverlay();
            } catch (Throwable ignored) {
            }
            try {
                holdLocks();
            } catch (Throwable ignored) {
            }
            handler.postDelayed(this, 500);
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        handler = new Handler(Looper.getMainLooper());
        notifications = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        dir = new File(getFilesDir(), "media");
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel channel = new NotificationChannel(CHANNEL, "Playback", NotificationManager.IMPORTANCE_LOW);
            channel.setShowBadge(false);
            notifications.createNotificationChannel(channel);
        }
        session = new MediaSession(this, "Mochy");
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                send("play");
            }

            @Override
            public void onPause() {
                send("pause");
            }

            @Override
            public void onSkipToNext() {
                send("next");
            }

            @Override
            public void onSkipToPrevious() {
                send("previous");
            }

            @Override
            public void onStop() {
                send("stop");
            }

            @Override
            public void onSeekTo(long position) {
                send("seek:" + position);
            }

            @Override
            public void onCustomAction(String action, Bundle extras) {
                if ("like".equals(action)) {
                    send("like");
                }
            }
        });
        overlay = new MiniOverlay(this, new MiniOverlay.Host() {
            @Override
            public void send(String command) {
                MediaService.this.send(command);
            }

            @Override
            public void open() {
                try {
                    Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
                    if (open != null) {
                        open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(open);
                    }
                } catch (Throwable ignored) {
                }
            }
        });
        session.setActive(true);
        applyState();
        Notification first = buildNotification();
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, first, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        } else {
            startForeground(NOTIFICATION_ID, first);
        }
        handler.post(poll);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && intent.getAction() != null && intent.getAction().startsWith(ACTION_PREFIX)) {
            send(intent.getAction().substring(ACTION_PREFIX.length()));
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onTaskRemoved(Intent rootIntent) {
        stopSelf();
    }

    @Override
    public void onDestroy() {
        handler.removeCallbacks(poll);
        releaseLocks();
        overlay.hide();
        try {
            session.setActive(false);
            session.release();
        } catch (Throwable ignored) {
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    // leaves a command for the rust app, written aside first so it never reads half of one
    private void send(String command) {
        try {
            File commands = new File(dir, "commands");
            commands.mkdirs();
            String name = String.format("%020d", System.currentTimeMillis() * 1000L + (commandCounter++ % 1000L));
            File tmp = new File(commands, name + ".tmp");
            FileOutputStream out = new FileOutputStream(tmp);
            out.write(command.getBytes("UTF-8"));
            out.close();
            tmp.renameTo(new File(commands, name + ".cmd"));
        } catch (Throwable ignored) {
        }
    }

    private void refresh() throws Exception {
        File file = new File(dir, "state.json");
        if (!file.exists()) {
            return;
        }
        String raw = readAll(file);
        if (raw.equals(lastRaw)) {
            return;
        }
        lastRaw = raw;
        JSONObject o = new JSONObject(raw);
        String newKey = o.optString("id", "");
        state = o.optString("state", "stopped");
        title = o.optString("title", "");
        artist = o.optString("artist", "");
        album = o.optString("album", "");
        durationMs = o.optLong("durationMs", 0);
        positionMs = o.optLong("positionMs", 0);
        liked = o.optBoolean("liked", false);
        mini = o.optBoolean("mini", false);
        if (!newKey.equals(artKey)) {
            artKey = newKey;
            art = null;
            loadArt(newKey, o.optString("artFile", ""), o.optString("artUrl", ""));
        }
        applyState();
        notifications.notify(NOTIFICATION_ID, buildNotification());
    }

    // keeps the cpu and wifi awake only while a song plays, taken again every few minutes so a crash can't leave it held
    private void holdLocks() {
        if (wakeLock == null) {
            PowerManager power = (PowerManager) getSystemService(POWER_SERVICE);
            wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "mochy:playback");
            wakeLock.setReferenceCounted(false);
            try {
                WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
                wifiLock = wifi.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "mochy:playback");
                wifiLock.setReferenceCounted(false);
            } catch (Throwable ignored) {
            }
        }
        if ("playing".equals(state)) {
            if (!wakeLock.isHeld()) {
                wakeLock.acquire(10 * 60 * 1000L);
            }
            if (wifiLock != null && !wifiLock.isHeld()) {
                wifiLock.acquire();
            }
        } else {
            releaseLocks();
        }
    }

    private void releaseLocks() {
        try {
            if (wakeLock != null && wakeLock.isHeld()) {
                wakeLock.release();
            }
        } catch (Throwable ignored) {
        }
        try {
            if (wifiLock != null && wifiLock.isHeld()) {
                wifiLock.release();
            }
        } catch (Throwable ignored) {
        }
    }

    // the mini player floats only while the app itself is out of sight and something is loaded, and asks once for the permission to draw over other apps
    private void updateOverlay() {
        if (!mini) {
            askedOverlay = false;
            overlay.hide();
            return;
        }
        boolean allowed = Build.VERSION.SDK_INT < 23 || Settings.canDrawOverlays(this);
        if (!allowed) {
            overlay.hide();
            if (!askedOverlay) {
                askedOverlay = true;
                try {
                    Intent ask = new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:" + getPackageName()));
                    ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(ask);
                } catch (Throwable ignored) {
                }
            }
            return;
        }
        if (MochyActivity.foreground || "stopped".equals(state)) {
            overlay.hide();
            return;
        }
        overlay.update(title.isEmpty() ? "Mochy" : title, artist, "playing".equals(state), liked);
    }

    // the cover comes from the song file's own picture or from a web address, off the main thread
    private void loadArt(final String key, final String file, final String url) {
        if (key.isEmpty() || (file.isEmpty() && url.isEmpty())) {
            return;
        }
        new Thread(new Runnable() {
            @Override
            public void run() {
                Bitmap bitmap = null;
                try {
                    byte[] bytes = null;
                    if (!file.isEmpty()) {
                        MediaMetadataRetriever retriever = new MediaMetadataRetriever();
                        try {
                            retriever.setDataSource(file);
                            bytes = retriever.getEmbeddedPicture();
                        } finally {
                            retriever.release();
                        }
                    } else if (url.startsWith("http")) {
                        HttpURLConnection connection = (HttpURLConnection) new URL(url).openConnection();
                        connection.setConnectTimeout(8000);
                        connection.setReadTimeout(8000);
                        InputStream in = connection.getInputStream();
                        ByteArrayOutputStream out = new ByteArrayOutputStream();
                        byte[] buffer = new byte[8192];
                        int read;
                        while ((read = in.read(buffer)) > 0) {
                            out.write(buffer, 0, read);
                        }
                        in.close();
                        bytes = out.toByteArray();
                    }
                    if (bytes != null && bytes.length > 0) {
                        BitmapFactory.Options bounds = new BitmapFactory.Options();
                        bounds.inJustDecodeBounds = true;
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, bounds);
                        int sample = 1;
                        while (bounds.outWidth / (sample * 2) >= 600) {
                            sample *= 2;
                        }
                        BitmapFactory.Options options = new BitmapFactory.Options();
                        options.inSampleSize = sample;
                        bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
                    }
                } catch (Throwable ignored) {
                }
                final Bitmap result = bitmap;
                if (result != null) {
                    handler.post(new Runnable() {
                        @Override
                        public void run() {
                            // the song may have changed while the picture was coming
                            if (key.equals(artKey)) {
                                art = result;
                                applyState();
                                notifications.notify(NOTIFICATION_ID, buildNotification());
                            }
                        }
                    });
                }
            }
        }).start();
    }

    private static String readAll(File file) throws Exception {
        FileInputStream in = new FileInputStream(file);
        try {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[4096];
            int read;
            while ((read = in.read(buffer)) > 0) {
                out.write(buffer, 0, read);
            }
            return out.toString("UTF-8");
        } finally {
            in.close();
        }
    }

    private int drawable(String name) {
        return getResources().getIdentifier(name, "drawable", getPackageName());
    }

    // the title, the cover and the moving timecode that the lock screen and the notification both draw from
    private void applyState() {
        MediaMetadata.Builder meta = new MediaMetadata.Builder();
        meta.putString(MediaMetadata.METADATA_KEY_TITLE, title.isEmpty() ? "Mochy" : title);
        meta.putString(MediaMetadata.METADATA_KEY_ARTIST, artist);
        meta.putString(MediaMetadata.METADATA_KEY_ALBUM, album);
        meta.putLong(MediaMetadata.METADATA_KEY_DURATION, durationMs > 0 ? durationMs : -1);
        if (art != null) {
            meta.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, art);
            meta.putBitmap(MediaMetadata.METADATA_KEY_ART, art);
        }
        session.setMetadata(meta.build());

        int code;
        float speed = 0f;
        if ("playing".equals(state)) {
            code = PlaybackState.STATE_PLAYING;
            speed = 1f;
        } else if ("paused".equals(state)) {
            code = PlaybackState.STATE_PAUSED;
        } else {
            code = PlaybackState.STATE_STOPPED;
        }
        PlaybackState.Builder playback = new PlaybackState.Builder();
        playback.setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_SKIP_TO_NEXT
                | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SEEK_TO | PlaybackState.ACTION_STOP);
        playback.setState(code, positionMs, speed, SystemClock.elapsedRealtime());
        int heart = drawable(liked ? "ic_like_on" : "ic_like_off");
        if (heart != 0) {
            playback.addCustomAction(new PlaybackState.CustomAction.Builder("like", liked ? "Unlike" : "Like", heart).build());
        }
        session.setPlaybackState(playback.build());
    }

    private PendingIntent action(String command) {
        Intent intent = new Intent(this, MediaService.class).setAction(ACTION_PREFIX + command);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 23 ? PendingIntent.FLAG_IMMUTABLE : 0);
        return PendingIntent.getService(this, command.hashCode(), intent, flags);
    }

    private Notification.Action button(String icon, String label, String command) {
        return new Notification.Action.Builder(Icon.createWithResource(this, drawable(icon)), label, action(command)).build();
    }

    private Notification buildNotification() {
        boolean playing = "playing".equals(state);
        Notification.Builder builder = Build.VERSION.SDK_INT >= 26 ? new Notification.Builder(this, CHANNEL) : new Notification.Builder(this);
        builder.setSmallIcon(Icon.createWithResource(this, drawable("ic_stat_note")));
        builder.setContentTitle(title.isEmpty() ? "Mochy" : title);
        builder.setContentText(title.isEmpty() ? "Nothing playing" : artist);
        if (art != null) {
            builder.setLargeIcon(art);
        }
        builder.setOnlyAlertOnce(true);
        builder.setShowWhen(false);
        builder.setOngoing(playing);
        builder.setVisibility(Notification.VISIBILITY_PUBLIC);
        Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (open != null) {
            builder.setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE));
        }
        builder.addAction(button("ic_previous", "Previous", "previous"));
        builder.addAction(playing ? button("ic_pause", "Pause", "pause") : button("ic_play", "Play", "play"));
        builder.addAction(button("ic_next", "Next", "next"));
        builder.addAction(button(liked ? "ic_like_on" : "ic_like_off", liked ? "Unlike" : "Like", "like"));
        builder.setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken()).setShowActionsInCompactView(0, 1, 2));
        return builder.build();
    }
}
