//! The font and icon licenses are distributed alongside these files.

use bevy::asset::embedded_asset;

pub fn embed(app: &mut bevy::prelude::App) {
    embedded_asset!(app, "Inter-Regular.ttf");
    embedded_asset!(app, "Inter-SemiBold.ttf");
    embedded_asset!(app, "leaf.png");
    embedded_asset!(app, "undo-2.png");
    embedded_asset!(app, "redo-2.png");
    embedded_asset!(app, "rotate-ccw.png");
    embedded_asset!(app, "shuffle.png");
    embedded_asset!(app, "dice-5.png");
    embedded_asset!(app, "folder-open.png");
    embedded_asset!(app, "save.png");
    embedded_asset!(app, "download.png");
    embedded_asset!(app, "chevron-down.png");
    embedded_asset!(app, "chevron-up.png");
    embedded_asset!(app, "chevron-left.png");
    embedded_asset!(app, "chevron-right.png");
    embedded_asset!(app, "search.png");
    embedded_asset!(app, "x.png");
    embedded_asset!(app, "check.png");
    embedded_asset!(app, "focus.png");
    embedded_asset!(app, "pencil.png");
    embedded_asset!(app, "sliders-horizontal.png");
    embedded_asset!(app, "sun.png");
    embedded_asset!(app, "wind.png");
    embedded_asset!(app, "box.png");
    embedded_asset!(app, "move-3d.png");
    embedded_asset!(app, "mouse.png");
    embedded_asset!(app, "sprout.png");
    embedded_asset!(app, "trees.png");
    embedded_asset!(app, "list-filter.png");
    embedded_asset!(app, "plus.png");
    embedded_asset!(app, "minus.png");
    embedded_asset!(app, "settings-2.png");
    embedded_asset!(app, "file-json.png");
    embedded_asset!(app, "layers.png");
    embedded_asset!(app, "image.png");
    embedded_asset!(app, "circle-help.png");
}
