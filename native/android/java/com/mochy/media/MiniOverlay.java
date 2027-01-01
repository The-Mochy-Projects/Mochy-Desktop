package com.mochy.media;

import android.content.Context;
import android.graphics.PixelFormat;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Build;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.WindowManager;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

// the floating mini player drawn over other apps: the title and artist, a heart, play and pause, and next, with the pink to blue wash behind them
final class MiniOverlay {
    interface Host {
        void send(String command);

        void open();
    }

    private static final int ACCENT = (int) 0xFFFF5CA8L;
    private static final int INK = (int) 0xFFFFFFFFL;
    private static final int INK_SOFT = (int) 0xB3FFFFFFL;

    // where the player was left, kept while the app lives
    private static int lastX = -1;
    private static int lastY = -1;

    private final Context context;
    private final Host host;
    private final WindowManager windows;
    private WindowManager.LayoutParams params;
    private LinearLayout root;
    private TextView titleView;
    private TextView lineView;
    private ImageButton likeButton;
    private ImageButton playButton;
    private boolean shown = false;
    private boolean lastLiked = false;
    private boolean lastPlaying = false;
    private boolean first = true;

    MiniOverlay(Context context, Host host) {
        this.context = context;
        this.host = host;
        this.windows = (WindowManager) context.getSystemService(Context.WINDOW_SERVICE);
    }

    private int dp(float value) {
        return (int) (value * context.getResources().getDisplayMetrics().density + 0.5f);
    }

    private int drawable(String name) {
        return context.getResources().getIdentifier(name, "drawable", context.getPackageName());
    }

    // shows the player if it isn't, and brings it up to date
    void update(String title, String line, boolean playing, boolean liked) {
        try {
            if (!shown) {
                show();
            }
            if (root == null) {
                return;
            }
            titleView.setText(title);
            lineView.setText(line);
            lineView.setVisibility(line.isEmpty() ? View.GONE : View.VISIBLE);
            if (first || playing != lastPlaying) {
                playButton.setImageResource(drawable(playing ? "ic_pause" : "ic_play"));
            }
            if (first || liked != lastLiked) {
                likeButton.setImageResource(drawable(liked ? "ic_like_on" : "ic_like_off"));
                if (!first && liked) {
                    pop();
                }
            }
            lastPlaying = playing;
            lastLiked = liked;
            first = false;
        } catch (Throwable ignored) {
        }
    }

    // the heart grows to 1.3 times over the first 40% of 400 ms and settles back
    private void pop() {
        likeButton.animate().cancel();
        likeButton.animate().scaleX(1.3f).scaleY(1.3f).setDuration(160).withEndAction(new Runnable() {
            @Override
            public void run() {
                likeButton.animate().scaleX(1f).scaleY(1f).setDuration(240).start();
            }
        }).start();
    }

    void hide() {
        if (!shown) {
            return;
        }
        shown = false;
        first = true;
        try {
            windows.removeView(root);
        } catch (Throwable ignored) {
        }
        root = null;
    }

    private void show() {
        build();
        int type = Build.VERSION.SDK_INT >= 26 ? WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY : WindowManager.LayoutParams.TYPE_PHONE;
        params = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.WRAP_CONTENT,
                type,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
                PixelFormat.TRANSLUCENT);
        params.gravity = Gravity.TOP | Gravity.START;
        params.x = lastX >= 0 ? lastX : dp(12);
        params.y = lastY >= 0 ? lastY : dp(120);
        windows.addView(root, params);
        shown = true;
    }

    private ImageButton button(int size, int fill, int tint, String icon, final String command) {
        ImageButton button = new ImageButton(context);
        GradientDrawable circle = new GradientDrawable();
        circle.setShape(GradientDrawable.OVAL);
        circle.setColor(fill);
        button.setBackground(circle);
        button.setScaleType(ImageView.ScaleType.FIT_CENTER);
        button.setPadding(dp(size / 4f), dp(size / 4f), dp(size / 4f), dp(size / 4f));
        button.setColorFilter(tint);
        button.setImageResource(drawable(icon));
        LinearLayout.LayoutParams layout = new LinearLayout.LayoutParams(dp(size), dp(size));
        layout.leftMargin = dp(4);
        button.setLayoutParams(layout);
        button.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View view) {
                host.send(command);
            }
        });
        return button;
    }

    private void build() {
        root = new LinearLayout(context);
        root.setOrientation(LinearLayout.HORIZONTAL);
        root.setGravity(Gravity.CENTER_VERTICAL);
        root.setPadding(dp(16), dp(8), dp(10), dp(8));
        // a dark base so the wash reads over any app, then the gradient from the mini player's design on top
        GradientDrawable base = new GradientDrawable();
        base.setColor((int) 0xE6121216L);
        base.setCornerRadius(dp(28));
        GradientDrawable wash = new GradientDrawable(GradientDrawable.Orientation.LEFT_RIGHT, new int[] {0x33FF5CA8, 0x335CC8FF});
        wash.setCornerRadius(dp(28));
        root.setBackground(new LayerDrawable(new Drawable[] {base, wash}));
        root.setElevation(dp(8));

        LinearLayout text = new LinearLayout(context);
        text.setOrientation(LinearLayout.VERTICAL);
        titleView = new TextView(context);
        titleView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        titleView.setTextColor(INK);
        titleView.setTypeface(titleView.getTypeface(), android.graphics.Typeface.BOLD);
        titleView.setSingleLine(true);
        titleView.setEllipsize(TextUtils.TruncateAt.END);
        titleView.setMaxWidth(dp(160));
        lineView = new TextView(context);
        lineView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        lineView.setTextColor(INK_SOFT);
        lineView.setSingleLine(true);
        lineView.setEllipsize(TextUtils.TruncateAt.END);
        lineView.setMaxWidth(dp(160));
        text.addView(titleView);
        text.addView(lineView);
        root.addView(text);

        likeButton = button(34, 0x00000000, ACCENT, "ic_like_off", "like");
        playButton = button(36, 0x26FFFFFF, INK, "ic_play", "toggle");
        ImageButton next = button(34, 0x00000000, INK, "ic_next", "next");
        root.addView(likeButton);
        root.addView(playButton);
        root.addView(next);

        // dragging the player anywhere that isn't a button moves it, and a tap opens the app
        final int slop = ViewConfiguration.get(context).getScaledTouchSlop();
        root.setOnTouchListener(new View.OnTouchListener() {
            private float downX;
            private float downY;
            private int startX;
            private int startY;
            private boolean dragging;

            @Override
            public boolean onTouch(View view, MotionEvent event) {
                switch (event.getActionMasked()) {
                    case MotionEvent.ACTION_DOWN:
                        downX = event.getRawX();
                        downY = event.getRawY();
                        startX = params.x;
                        startY = params.y;
                        dragging = false;
                        return true;
                    case MotionEvent.ACTION_MOVE:
                        float dx = event.getRawX() - downX;
                        float dy = event.getRawY() - downY;
                        if (!dragging && (Math.abs(dx) > slop || Math.abs(dy) > slop)) {
                            dragging = true;
                        }
                        if (dragging) {
                            params.x = Math.max(0, startX + (int) dx);
                            params.y = Math.max(0, startY + (int) dy);
                            lastX = params.x;
                            lastY = params.y;
                            try {
                                windows.updateViewLayout(root, params);
                            } catch (Throwable ignored) {
                            }
                        }
                        return true;
                    case MotionEvent.ACTION_UP:
                        if (!dragging) {
                            host.open();
                        }
                        return true;
                    default:
                        return false;
                }
            }
        });
    }
}
