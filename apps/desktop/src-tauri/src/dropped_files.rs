//! Files and folders dragged onto a Box window from the file manager. Box grants them itself, from the paths the
//! system's drop event names, and hands the page only the grants: the page never names a path it may read.

use arcade_core::Arcade;
use arcade_core::grants::{SelectedDirectory, SelectedFile};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager};

/// What the page receives: the dropped files, the dropped folders, and how many items Box couldn't take.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DroppedItems {
    files: Vec<SelectedFile>,
    folders: Vec<SelectedDirectory>,
    skipped: usize,
}

/// Grants each dropped path: a regular file as an input file, a folder as an input folder.
fn grant(runtime: &Arcade, paths: &[PathBuf]) -> DroppedItems {
    let mut items = DroppedItems::default();
    for path in paths {
        let granted = if path.is_dir() {
            runtime
                .grant_input_directory(path)
                .map(|folder| items.folders.push(folder))
                .is_ok()
        } else {
            runtime
                .grants()
                .grant(path)
                .map(|file| items.files.push(file))
                .is_ok()
        };
        if !granted {
            items.skipped += 1;
        }
    }
    items
}

/// Tells `window`'s page whether something is being dragged over it, and what was dropped.
pub(crate) fn handle(window: &tauri::WebviewWindow, event: &tauri::DragDropEvent) {
    match event {
        tauri::DragDropEvent::Enter { .. } => {
            let _ = window.emit_to(window.label(), "arcade://drag-over", true);
        }
        tauri::DragDropEvent::Leave => {
            let _ = window.emit_to(window.label(), "arcade://drag-over", false);
        }
        tauri::DragDropEvent::Drop { paths, .. } => {
            let _ = window.emit_to(window.label(), "arcade://drag-over", false);
            let runtime = window.state::<Arc<Arcade>>().inner().clone();
            let target = window.clone();
            let paths = paths.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let items = grant(&runtime, &paths);
                let _ = target.emit_to(target.label(), "arcade://files-dropped", items);
            });
        }
        _ => {}
    }
}
