// the folders and single files on this computer that mochy plays from

use super::settings::{action_pill, card_group, light_badge, row_divider, section_title};
use super::settings_parts::head;
use super::settings_prefs::Category;
use super::Shell;
use crate::theme::{font, TEXT, TEXT_SECONDARY};
use crate::ui::{col, id, id_at, row, text, El, Ui};

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    if ui.clicked(id("loc-add")) {
        shell.backend.pick_music_folder();
    }
    if ui.clicked(id("loc-files")) {
        shell.backend.pick_local_files();
    }
    if ui.clicked(id("loc-scan-os")) {
        shell.backend.scan_os_local();
    }
    if ui.clicked(id("loc-rescan")) {
        shell.backend.rescan_local();
    }
    let mut remove_folder = None;
    for (idx, folder) in shell.settings.shared_folders.iter().enumerate() {
        if ui.clicked(id_at("loc-rm", idx)) {
            remove_folder = Some(folder.clone());
        }
    }
    if let Some(folder) = remove_folder {
        shell.backend.remove_local_folder(folder);
    }
    let mut remove_file = None;
    for (idx, file) in shell.settings.local_files.iter().enumerate() {
        if ui.clicked(id_at("loc-file-rm", idx)) {
            remove_file = Some(file.clone());
        }
    }
    if let Some(file) = remove_file {
        shell.backend.remove_local_file(file);
    }

    let mut list = card_group();
    if shell.settings.shared_folders.is_empty() {
        list = list.child(text("No folders yet. Add one and its songs show up in your library, played right from where they are.", font(13.0, *TEXT_SECONDARY).line_height(1.4)).wrap().p(14.0));
    } else {
        for (idx, folder) in shell.settings.shared_folders.iter().enumerate() {
            if idx > 0 {
                list = list.child(row_divider());
            }
            list = list.child(
                row()
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .gap(10.0)
                    .child(light_badge("folder"))
                    .child(text(folder.clone(), font(13.0, *TEXT).lines(1)).grow(1.0).min_w(0.0))
                    .child(action_pill(ui, id_at("loc-rm", idx), "Remove", true, false)),
            );
        }
    }

    let mut out = col()
        .w_full()
        .child(head(Category::Local))
        .child(
            row()
                .w_full()
                .wrap()
                .gap(10.0)
                .margin(0.0, 0.0, 14.0, 0.0)
                .child(action_pill(ui, id("loc-add"), "Add folder", false, true))
                .child(action_pill(ui, id("loc-files"), "Add songs", false, false))
                .child(action_pill(ui, id("loc-scan-os"), "Find music for me", false, false))
                .child(action_pill(ui, id("loc-rescan"), "Look again", false, false)),
        )
        .child(section_title("Folders Mochy looks in"))
        .child(list);

    if !shell.settings.local_files.is_empty() {
        let mut files = card_group();
        for (idx, file) in shell.settings.local_files.iter().enumerate() {
            if idx > 0 {
                files = files.child(row_divider());
            }
            let name = std::path::Path::new(file)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(file.as_str())
                .to_string();
            files = files.child(
                row()
                    .w_full()
                    .px(14.0)
                    .py(10.0)
                    .gap(10.0)
                    .child(light_badge("music"))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(name, font(13.0, *TEXT).lines(1)))
                            .child(text(file.clone(), font(11.0, *TEXT_SECONDARY).lines(1))),
                    )
                    .child(action_pill(ui, id_at("loc-file-rm", idx), "Remove", true, false)),
            );
        }
        out = out.child(section_title("Single songs")).child(files);
    }
    out
}
