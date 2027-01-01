package com.mochy.media;

import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import java.util.ArrayList;

// the rust app's own activity: it asks for the permissions the app needs and starts the service behind the media notification
public class MochyActivity extends NativeActivity {
    // true while the app itself is on screen, when the floating mini player has nothing to add
    public static volatile boolean foreground = false;

    @Override
    protected void onResume() {
        super.onResume();
        foreground = true;
    }

    @Override
    protected void onPause() {
        foreground = false;
        super.onPause();
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        try {
            ArrayList<String> wanted = new ArrayList<String>();
            if (Build.VERSION.SDK_INT >= 33) {
                wanted.add("android.permission.POST_NOTIFICATIONS");
                wanted.add("android.permission.READ_MEDIA_AUDIO");
            } else {
                wanted.add("android.permission.READ_EXTERNAL_STORAGE");
            }
            ArrayList<String> missing = new ArrayList<String>();
            for (String permission : wanted) {
                if (checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
                    missing.add(permission);
                }
            }
            if (!missing.isEmpty()) {
                requestPermissions(missing.toArray(new String[0]), 1);
            }
        } catch (Throwable ignored) {
        }
        try {
            Intent intent = new Intent(this, MediaService.class);
            if (Build.VERSION.SDK_INT >= 26) {
                startForegroundService(intent);
            } else {
                startService(intent);
            }
        } catch (Throwable ignored) {
        }
    }
}
