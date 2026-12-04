//! 出力の「場面の絵」と動画の、場面の設定: 箱を置く場所（棚、テーブル）と、いっしょに置く 3D の物。
//!
//! 場面は案件の一部（保存され、元に戻せる）。続けて変えているあいだ（ドラッグなど）は、元に戻すのを 1 回ぶんにまとめる。

use eframe::egui;
use pakenoba_core::project::Asset;
use pakenoba_core::scene::{Backdrop, Material, OBJECT_SIZE, Object, Scene, Shelf, Table};
use pakenoba_i18n::t;

use super::App;
use super::outputs::form_row;

/// 続けて変えたとみなす間（秒）。
const EDIT_PAUSE: f64 = 0.8;

/// 材質の、画面に出す名前。
fn material_name(m: Material) -> &'static str {
    match m {
        Material::White => t!("White"),
        Material::Oak => t!("Light wood (oak)"),
        Material::Walnut => t!("Dark wood (walnut)"),
        Material::Black => t!("Black (matte)"),
        Material::Metal => t!("Metal (brushed)"),
        Material::Marble => t!("White marble"),
        Material::Stone => t!("Black stone"),
        Material::Linen => t!("Linen cloth"),
        Material::LightGray => t!("Light gray"),
        Material::DarkGray => t!("Dark gray"),
        Material::Concrete => t!("Concrete"),
        Material::Kraft => t!("Kraft paper"),
        Material::Red => t!("Red (lacquer)"),
    }
}

/// 材質を選ぶ欄。
fn material_combo(ui: &mut egui::Ui, id: &str, value: &mut Material) {
    egui::ComboBox::from_id_salt(id).width(ui.available_width()).selected_text(material_name(*value)).show_ui(ui, |ui| {
        for m in Material::ALL {
            ui.selectable_value(value, m, material_name(m));
        }
    });
}

/// あってもなくてもよい材質（チェックと、材質の欄）。
fn optional_material(ui: &mut egui::Ui, id: &str, value: &mut Option<Material>, fallback: Material) {
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *value = on.then_some(value.unwrap_or(fallback));
        }
        if let Some(m) = value {
            material_combo(ui, id, m);
        } else {
            ui.weak(t!("None"));
        }
    });
}

impl App {
    /// 場面の設定（置く場所と、いっしょに置く物）。変えたら、元に戻せるように覚え、プレビューを出す。
    pub(super) fn scene_settings(&mut self, ui: &mut egui::Ui) {
        let mut scene = self.scene.clone();
        let mut add = false;
        let variants: Vec<(u32, String)> = self.variants.list.iter().map(|v| (v.id, v.name.clone())).collect();
        scene_form(ui, &mut scene, &mut add, &variants);
        if scene != self.scene {
            let now = ui.input(|i| i.time);
            let key = egui::Id::unique("scene-edit-time");
            let last: Option<f64> = ui.ctx().data(|d| d.get_temp(key));
            if last.is_none_or(|t| now - t > EDIT_PAUSE) {
                self.checkpoint();
            }
            ui.ctx().data_mut(|d| d.insert_temp(key, now));
            self.scene = scene;
            self.show_scene_preview();
        }
        if add {
            self.add_scene_object();
        }
    }

    /// 場面の絵のプレビューを出す（まだ出ていなければ）。
    fn show_scene_preview(&mut self) {
        if self.output_kind == super::outputs::SHELF_OUTPUT && self.movie_preview.is_none() {
            self.toggle_still_preview();
        }
    }

    /// 3D の物のファイルを選んでもらい、場面に置く。箱の手前、少し横に、箱に見合う大きさで置く。
    pub(super) fn add_scene_object(&mut self) {
        let exts: Vec<String> = super::objects::EXTENSIONS.iter().flat_map(|e| [e.to_string(), e.to_ascii_uppercase()]).collect();
        let Some(path) = rfd::FileDialog::new().set_title(t!("Choose a 3D object")).add_filter(t!("3D objects (GLB, glTF, OBJ)"), &exts).pick_file() else { return };
        match self.import_scene_object(&path) {
            Ok(()) => self.show_scene_preview(),
            Err(e) => self.say(e),
        }
    }

    /// 3D の物を読み、決まった形の GLB にして、場面に足す。
    pub(super) fn import_scene_object(&mut self, path: &std::path::Path) -> Result<(), String> {
        let thing = super::objects::read_file(path)?;
        let bytes = super::objects::to_glb(&thing)?;
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("object");
        let file = Asset::new(format!("{stem}.glb"), bytes, [0.0, 0.0], super::file::now_local());
        // 箱の大きさ（閉じた箱の、横と高さのうち小さいほう）から、置く大きさと場所を決める。
        let closed = self.template.build_mesh_at(self.fold, [1.0, 1.0]);
        let (lo, hi) = closed.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| (std::array::from_fn(|k| lo[k].min(v.pos[k])), std::array::from_fn(|k| hi[k].max(v.pos[k]))));
        let (w, h, d) = (hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
        let across = w.max(d);
        let size = (across.min(h) * 0.8).clamp(*OBJECT_SIZE.start(), *OBJECT_SIZE.end());
        let near = w.min(d);
        let object = Object { file, at: [0.0, 0.0, near / 2.0 + size * 0.6 + 10.0], turn: 0.0, tilt: 0.0, size, hidden: false, upper: false };
        self.checkpoint();
        self.scene.objects.push(object);
        self.say(t!("Added {} to the scene", path.file_name().and_then(|n| n.to_str()).unwrap_or("")));
        Ok(())
    }
}

/// 場面の設定の欄（場面の写しを変える）。`add` は、物を足すボタンが押されたか。
/// `variants` は、案件のバリエーション（印と名前）。棚の上の段に並べるものを選ぶのに使う。
fn scene_form(ui: &mut egui::Ui, scene: &mut Scene, add: &mut bool, variants: &[(u32, String)]) {
    form_row(ui, t!("Place"), |ui| {
        let mut which = match scene.backdrop {
            Backdrop::None => 0,
            Backdrop::Shelf(_) => 1,
            Backdrop::Table(_) => 2,
        };
        if super::kit::segmented(ui, &mut which, &[(0, t!("Nothing"), t!("Only the background color")), (1, t!("Shelf"), t!("Copies of the box on a store shelf")), (2, t!("Table"), t!("One box on a table, with a wall behind"))]) {
            scene.backdrop = match which {
                1 => Backdrop::Shelf(Shelf::default()),
                2 => Backdrop::Table(Table::default()),
                _ => Backdrop::None,
            };
        }
    });
    match &mut scene.backdrop {
        Backdrop::None => {}
        Backdrop::Shelf(shelf) => {
            form_row(ui, t!("Shelf board"), |ui| material_combo(ui, "shelf-board", &mut shelf.board));
            form_row(ui, t!("Back panel"), |ui| material_combo(ui, "shelf-back", &mut shelf.back));
            form_row(ui, t!("Price rail"), |ui| optional_material(ui, "shelf-rail", &mut shelf.rail, Material::Black));
            form_row(ui, t!("Side by side"), |ui| {
                ui.add(egui::DragValue::new(&mut shelf.across).range(1..=9).speed(0.05));
            });
            form_row(ui, t!("Rows back"), |ui| {
                ui.add(egui::DragValue::new(&mut shelf.deep).range(1..=4).speed(0.05));
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new(t!("Upper shelf")).strong());
            form_row(ui, "", |ui| {
                ui.add_enabled(shelf.upper_across == 0, egui::Checkbox::new(&mut shelf.upper, t!("Shelf above"))).on_hover_text(t!("The board of the shelf above. It is always drawn when boxes stand on it"));
            });
            form_row(ui, t!("Side by side"), |ui| {
                ui.add(egui::DragValue::new(&mut shelf.upper_across).range(0..=9).speed(0.05)).on_hover_text(t!("Boxes on the upper shelf (0 for none). They stand closed"));
            });
            if shelf.upper_across > 0 {
                form_row(ui, t!("Rows back"), |ui| {
                    ui.add(egui::DragValue::new(&mut shelf.upper_deep).range(1..=4).speed(0.05));
                });
                if !variants.is_empty() {
                    form_row(ui, t!("Variant"), |ui| {
                        let name = |v: Option<u32>| match v.and_then(|id| variants.iter().find(|(i, _)| *i == id)) {
                            Some((_, name)) => name.clone(),
                            None => t!("Same as the lower shelf").to_owned(),
                        };
                        egui::ComboBox::from_id_salt("upper-variant").width(ui.available_width()).selected_text(name(shelf.upper_variant)).show_ui(ui, |ui| {
                            ui.selectable_value(&mut shelf.upper_variant, None, t!("Same as the lower shelf"));
                            for (id, label) in variants {
                                ui.selectable_value(&mut shelf.upper_variant, Some(*id), label);
                            }
                        })
                        .response
                        .on_hover_text(t!("The lower shelf shows the variant you are editing"));
                    });
                }
            }
        }
        Backdrop::Table(table) => {
            form_row(ui, t!("Table top"), |ui| material_combo(ui, "table-top", &mut table.top));
            form_row(ui, t!("Wall"), |ui| optional_material(ui, "table-wall", &mut table.wall, Material::LightGray));
        }
    }
    let upper_shelf = matches!(scene.backdrop, Backdrop::Shelf(shelf) if shelf.has_upper());
    ui.add_space(6.0);
    ui.label(egui::RichText::new(t!("3D objects")).strong());
    let mut remove = None;
    for (i, object) in scene.objects.iter_mut().enumerate() {
        ui.push_id(("scene-object", i), |ui| {
            egui::Frame::group(ui.style()).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let mut shown = !object.hidden;
                    if ui.checkbox(&mut shown, "").on_hover_text(t!("Show in the picture")).changed() {
                        object.hidden = !shown;
                    }
                    ui.label(&object.file.name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("✕").on_hover_text(t!("Remove from the scene")).clicked() {
                            remove = Some(i);
                        }
                    });
                });
                if upper_shelf {
                    form_row(ui, "", |ui| {
                        ui.checkbox(&mut object.upper, t!("On the upper shelf")).on_hover_text(t!("Up is measured from the upper shelf board"));
                    });
                }
                let mm = t!(" mm");
                form_row(ui, t!("Across"), |ui| {
                    ui.add(egui::DragValue::new(&mut object.at[0]).speed(1.0).max_decimals(1).suffix(mm)).on_hover_text(t!("To the right of the box (minus is left)"));
                });
                form_row(ui, t!("Forward"), |ui| {
                    ui.add(egui::DragValue::new(&mut object.at[2]).speed(1.0).max_decimals(1).suffix(mm)).on_hover_text(t!("Toward the front from the middle of the box (minus is behind)"));
                });
                form_row(ui, t!("Up"), |ui| {
                    ui.add(egui::DragValue::new(&mut object.at[1]).speed(1.0).max_decimals(1).suffix(mm)).on_hover_text(t!("Height of the bottom above where the box stands"));
                });
                form_row(ui, t!("Size"), |ui| {
                    ui.add(egui::DragValue::new(&mut object.size).range(OBJECT_SIZE).speed(1.0).max_decimals(1).suffix(mm)).on_hover_text(t!("Length of the longest side"));
                });
                form_row(ui, t!("Turn"), |ui| {
                    ui.add(egui::DragValue::new(&mut object.turn).range(-360.0..=360.0).speed(1.0).max_decimals(0).suffix("°"));
                });
                form_row(ui, t!("Stand up"), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut object.tilt).range(-180.0..=180.0).speed(1.0).max_decimals(0).suffix("°"));
                        if ui.small_button(t!("Z up")).on_hover_text(t!("For objects made with Z as up (from CAD and some 3D apps): stands them up")).clicked() {
                            object.tilt = if object.tilt == -90.0 { 0.0 } else { -90.0 };
                        }
                    });
                });
            });
        });
    }
    if let Some(i) = remove {
        scene.objects.remove(i);
    }
    if ui.button(t!("Add a 3D object…")).on_hover_text(t!("GLB, glTF or OBJ. It is kept inside the project file")).clicked() {
        *add = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::Initial;
    use super::*;

    #[test]
    fn 物を取り込むと_箱の手前に置かれ_元に戻せる() {
        let mut app = App::new(&Initial::default());
        let dir = std::env::temp_dir().join(format!("pakenoba-scene-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cup.obj");
        std::fs::write(&path, "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n").unwrap();
        app.import_scene_object(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(app.scene.objects.len(), 1);
        let object = &app.scene.objects[0];
        assert_eq!(object.file.name, "cup.glb");
        assert!(object.at[2] > 0.0 && object.size > 1.0, "{:?} {}", object.at, object.size);
        // 決まった形の GLB として、読み戻せる。
        assert!(super::super::objects::loaded(object).is_some());
        app.undo();
        assert!(app.scene.objects.is_empty());
    }
}
