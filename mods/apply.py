#!/usr/bin/env python3
"""Puts the Android changes onto a fresh copy of Mochy Desktop.

usage: apply.py <upstream checkout> <this repo's checkout>

The upstream code is never kept in this repo. Each build takes the version asked for from
ryukeicii/Mochy-Desktop, copies the files that belong only to the Android build over it,
and makes the small edits below by looking for the text around them, not by line number,
so a new upstream version usually takes them without changes.
"""
import re
import shutil
import sys
from pathlib import Path

src = Path(sys.argv[1])
mods = Path(sys.argv[2])


def fail(message):
    print("::error::" + message)
    sys.exit(1)


def read(rel):
    path = src / rel
    if not path.exists():
        fail(f"{rel} isn't in the upstream code any more")
    return path.read_text(encoding="utf-8")


def write(rel, text):
    (src / rel).write_text(text, encoding="utf-8")


def edit(rel, old, new, count=1):
    text = read(rel)
    found = text.count(old)
    if found != count:
        fail(f"{rel}: expected {count} place(s) matching, found {found}, for:\n{old}")
    write(rel, text.replace(old, new))


# ---- files that only the android build has
FILES = [
    "native/android/AndroidManifest.xml",
    "native/android/java/com/mochy/media/MochyActivity.java",
    "native/android/java/com/mochy/media/MediaService.java",
    "native/android/java/com/mochy/media/MiniOverlay.java",
    "native/src/shell/android_bridge.rs",
]
for rel in FILES:
    origin = mods / rel
    if not origin.exists():
        fail(f"{rel} is missing from this repo, it has to be added to it")
    target = src / rel
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(origin, target)

# ---- the music folder: the scanner looks in the phone's storage, and "Add folder" takes the folder set aside for the player
edit(
    "core/src/local/mod.rs",
    '    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]\n',
    '''    // android: the phone's shared storage plus any sd card or usb drive android mounts under /storage
    #[cfg(target_os = "android")]
    {
        roots.push(PathBuf::from("/storage/emulated/0"));
        if let Ok(entries) = fs::read_dir("/storage") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name == "emulated" || name == "self" {
                    continue;
                }
                let p = entry.path();
                if p.is_dir() {
                    roots.push(p);
                }
            }
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows", target_os = "android")))]
''',
)

edit(
    "native/src/system.rs",
    '''#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) async fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}
''',
    '''#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) async fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}

// android has no folder dialog for an activity without java code, so "Add folder" there adds this one folder when it exists and can be read
#[cfg(target_os = "android")]
pub(crate) fn android_music_folders() -> Vec<PathBuf> {
    let p = PathBuf::from("/storage/emulated/0/Music/exteraGram");
    if std::fs::read_dir(&p).is_ok() {
        vec![p]
    } else {
        Vec::new()
    }
}
''',
)

backend = read("native/src/backend.rs")
pattern = re.compile(r'^([ \t]*)if let Some\(folder\) = crate::system::pick_folder\("Add a music folder"\)\.await \{\n', re.M)
if len(pattern.findall(backend)) != 1:
    fail("native/src/backend.rs: the 'Add a music folder' line wasn't found exactly once")


def backend_block(match):
    i = match.group(1)
    lines = [
        '// android has no folder dialog, so it takes the folder set aside for the player instead',
        '#[cfg(target_os = "android")]',
        'let picked: Option<std::path::PathBuf> = crate::system::android_music_folders().into_iter().next();',
        '#[cfg(not(target_os = "android"))]',
        'let picked: Option<std::path::PathBuf> = crate::system::pick_folder("Add a music folder").await;',
        '#[cfg(target_os = "android")]',
        '{',
        '    if picked.is_none() {',
        '        let _ = outgoing.send(Reply::Toast("Can\'t read your music folder. Open Android Settings > Apps > Mochy Native > Permissions and allow Music and audio.".into()));',
        '        wake();',
        '    }',
        '}',
        'if let Some(folder) = picked {',
    ]
    return "".join(i + line + "\n" for line in lines)


write("native/src/backend.rs", pattern.sub(backend_block, backend))

# ---- the media notification: the bridge is hooked into the shell next to the windows one
edit("native/src/shell/mod.rs", "mod smtc_bridge;\n", 'mod smtc_bridge;\n#[cfg(target_os = "android")]\nmod android_bridge;\n')
edit(
    "native/src/shell/mod.rs",
    "    smtc: smtc_bridge::SmtcState,\n",
    '    smtc: smtc_bridge::SmtcState,\n    #[cfg(target_os = "android")]\n    android_media: android_bridge::AndroidMediaState,\n',
)
edit(
    "native/src/shell/mod.rs",
    "            smtc: smtc_bridge::SmtcState::default(),\n",
    '            smtc: smtc_bridge::SmtcState::default(),\n            #[cfg(target_os = "android")]\n            android_media: android_bridge::AndroidMediaState::default(),\n',
    1,
)
edit(
    "native/src/shell/mod.rs",
    "        self.poll_smtc();\n",
    '        self.poll_smtc();\n        #[cfg(target_os = "android")]\n        self.poll_android_media();\n',
    2,
)
edit(
    "native/src/shell/mod.rs",
    "        self.sync_smtc();\n",
    '        self.sync_smtc();\n        #[cfg(target_os = "android")]\n        self.sync_android_media();\n',
    2,
)
edit(
    "native/src/lib.rs",
    '''            shell.start_smtc(window_hwnd(&window));
            shell
        };
''',
    '''            shell.start_smtc(window_hwnd(&window));
            shell
        };
        #[cfg(target_os = "android")]
        let shell = {
            let mut shell = shell;
            shell.start_android_media();
            shell
        };
''',
)

# ---- the build script: the notification's icons and its java, compiled to a dex the apk carries
ICONS = {
    "ic_play": "M8,5v14l11,-7z",
    "ic_pause": "M6,19h4V5H6v14zM14,5v14h4V5h-4z",
    "ic_next": "M6,18l8.5,-6L6,6v12zM16,6v12h2V6h-2z",
    "ic_previous": "M6,6h2v12H6zM9.5,12l8.5,6V6z",
    "ic_like_off": "M16.5,3c-1.74,0 -3.41,0.81 -4.5,2.09C10.91,3.81 9.24,3 7.5,3 4.42,3 2,5.42 2,8.5c0,3.78 3.4,6.86 8.55,11.54L12,21.35l1.45,-1.32C18.6,15.36 22,12.28 22,8.5 22,5.42 19.58,3 16.5,3zM12.1,18.55l-0.1,0.1 -0.1,-0.1C7.14,14.24 4,11.39 4,8.5 4,6.5 5.5,5 7.5,5c1.54,0 3.04,0.99 3.57,2.36h1.87C13.46,5.99 14.96,5 16.5,5c2,0 3.5,1.5 3.5,3.5 0,2.89 -3.14,5.74 -7.9,10.05z",
    "ic_like_on": "M12,21.35l-1.45,-1.32C5.4,15.36 2,12.28 2,8.5 2,5.42 4.42,3 7.5,3c1.74,0 3.41,0.81 4.5,2.09C13.09,3.81 14.76,3 16.5,3 19.58,3 22,5.42 22,8.5c0,3.78 -3.4,6.86 -8.55,11.54L12,21.35z",
    "ic_stat_note": "M12,3v10.55c-0.59,-0.34 -1.27,-0.55 -2,-0.55 -2.21,0 -4,1.79 -4,4s1.79,4 4,4 4,-1.79 4,-4V7h4V3h-6z",
}
icon_lines = "".join(f'vector_icon {name} "{path}"\n' for name, path in ICONS.items())
edit(
    "scripts/build-android.sh",
    '"$TOOLS/llvm-strip" --strip-unneeded -o "$STAGE/lib/arm64-v8a/libmochy_native.so" "$LIB"\n',
    '''"$TOOLS/llvm-strip" --strip-unneeded -o "$STAGE/lib/arm64-v8a/libmochy_native.so" "$LIB"

# the icons on the media notification, white vector shapes drawn here so they need no files of their own
mkdir -p "$STAGE/res/drawable"
vector_icon() {
  cat > "$STAGE/res/drawable/$1.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
    <path android:fillColor="#FFFFFFFF" android:pathData="$2" />
</vector>
XML
}
'''
    + icon_lines
    + '''
# the media notification's java: the activity that asks for permissions and the service behind the notification, compiled to a dex the apk carries
echo "Compiling the media notification..."
mkdir -p "$STAGE/classes" "$STAGE/dex"
javac --release 8 -classpath "$PLATFORM" -d "$STAGE/classes" $(find native/android/java -name '*.java')
"$BUILD_TOOLS/d8" --release --min-api "$API" --lib "$PLATFORM" --output "$STAGE/dex" $(find "$STAGE/classes" -name '*.class')
''',
)
edit(
    "scripts/build-android.sh",
    '(cd "$STAGE" && zip -q base.apk lib/arm64-v8a/libmochy_native.so)\n',
    '(cd "$STAGE" && zip -q base.apk lib/arm64-v8a/libmochy_native.so)\n(cd "$STAGE/dex" && zip -q ../base.apk classes.dex)\n',
)

print("android changes applied")
