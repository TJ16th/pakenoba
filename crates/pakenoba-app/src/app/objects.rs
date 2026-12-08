//! 場面にいっしょに置く 3D の物（カメラの箱の前のカメラ など）。
//!
//! 取り込むのは glTF（.glb と .gltf）と OBJ（.obj。あれば .mtl と絵も）。取り込んだ物は、三角形と絵と色だけの
//! 決まった形の GLB に直して、案件の中に持つ（外のファイルを見に行かなくても開けるように）。
//! 描くときは、物を場面の向き（`scene::Frame`）に合わせて回し、いちばん長い辺を決めた大きさにして、底の真ん中を決めた場所に置く。
//! 三角形の種類は 6 から上（小数は粗さ、7 から上は金属）で、物の絵を紙の絵の場所に入れて描く。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use pakenoba_core::scene::Object;
use pakenoba_core::template::Vertex;
use pakenoba_i18n::t;

use super::scene::Frame;

/// 取り込める物のファイルの拡張子。
pub(super) const EXTENSIONS: [&str; 3] = ["glb", "gltf", "obj"];

/// 物の絵の、長いほうの辺の上限（画素）。大きな絵は縮めて持つ。
const MAX_TEXTURE: usize = 2048;

/// 物の絵（RGBA、sRGB。アルファは乗算なし）。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// 物の部分 1 つ（同じ材質の三角形）。
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Part {
    pub pos: Vec<[f32; 3]>,
    pub normal: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub index: Vec<u32>,
    /// 色の絵（色の倍率は、絵に掛けてある）。なければ `color` 一色。
    pub image: Option<Arc<Image>>,
    /// 色（線形。絵があるときは使わない）。
    pub color: [f32; 4],
    pub rough: f32,
    pub metal: f32,
}

/// 物 1 つ。
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Thing {
    pub parts: Vec<Part>,
}

impl Thing {
    /// すべての点の、外接する箱。
    pub(super) fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in self.parts.iter().flat_map(|part| &part.pos) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }

    fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.index.len() / 3).sum()
    }
}

// ---- 読む ----

/// 物のファイルを読む。.gltf と .obj は、同じフォルダーにある絵や .mtl も読む。
pub(super) fn read_file(path: &Path) -> Result<Thing, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let bytes = std::fs::read(path).map_err(|e| t!("Could not read {}: {e}", path.display()))?;
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let thing = match ext.as_str() {
        "obj" => read_obj(&bytes, &folder)?,
        _ => read_gltf(&bytes, &|uri| std::fs::read(folder.join(percent_decode(uri))).ok())?,
    };
    if thing.triangles() == 0 {
        return Err(t!("The 3D file has no triangles").to_owned());
    }
    Ok(thing)
}

/// glTF（GLB か JSON）を読む。`external` は、外のファイル（バッファと絵）を名前から読むもの。
pub(super) fn read_gltf(bytes: &[u8], external: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Thing, String> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| t!("Could not read the glTF: {e}"))?;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for buffer in gltf.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Bin => gltf.blob.clone().ok_or(t!("The GLB has no binary data"))?,
            gltf::buffer::Source::Uri(uri) => uri_bytes(uri, external).ok_or_else(|| t!("Could not read the glTF buffer {uri}"))?,
        };
        buffers.push(data);
    }
    let mut images: HashMap<usize, Option<Arc<Image>>> = HashMap::new();
    let mut image_of = |img: gltf::Image| -> Option<Arc<Image>> {
        images
            .entry(img.index())
            .or_insert_with(|| {
                let data = match img.source() {
                    gltf::image::Source::View { view, .. } => {
                        let buf = buffers.get(view.buffer().index())?;
                        buf.get(view.offset()..view.offset() + view.length())?.to_vec()
                    }
                    gltf::image::Source::Uri { uri, .. } => uri_bytes(uri, external)?,
                };
                decode(&data).ok().map(Arc::new)
            })
            .clone()
    };
    let mut thing = Thing::default();
    let scene = gltf.default_scene().or_else(|| gltf.scenes().next());
    let mut stack: Vec<(gltf::Node, [[f32; 4]; 4])> = match &scene {
        Some(scene) => scene.nodes().map(|n| (n, IDENTITY)).collect(),
        // 場面のない glTF は、どの親にも入っていない節を並べる。
        None => {
            let children: std::collections::HashSet<usize> = gltf.nodes().flat_map(|n| n.children().map(|c| c.index()).collect::<Vec<_>>()).collect();
            gltf.nodes().filter(|n| !children.contains(&n.index())).map(|n| (n, IDENTITY)).collect()
        }
    };
    while let Some((node, parent)) = stack.pop() {
        let world = mul(parent, node.transform().matrix());
        for child in node.children() {
            stack.push((child, world));
        }
        let Some(mesh) = node.mesh() else { continue };
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let reader = prim.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let Some(pos) = reader.read_positions() else { continue };
            let pos: Vec<[f32; 3]> = pos.map(|p| transform_point(&world, p)).collect();
            let index: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().filter(|&i| (i as usize) < pos.len()).collect(),
                None => (0..pos.len() as u32).collect(),
            };
            let index = index[..index.len() / 3 * 3].to_vec();
            let flip = det3(&world) < 0.0;
            let index = if flip { index.chunks_exact(3).flat_map(|t| [t[0], t[2], t[1]]).collect() } else { index };
            let normal = match reader.read_normals() {
                Some(n) => n.map(|n| normalize(transform_dir(&world, n))).collect::<Vec<_>>(),
                None => smooth_normals(&pos, &index),
            };
            let material = prim.material();
            let pbr = material.pbr_metallic_roughness();
            let texture = pbr.base_color_texture();
            let set = texture.as_ref().map_or(0, |t| t.tex_coord());
            let uv: Vec<[f32; 2]> = match reader.read_tex_coords(set) {
                Some(c) => c.into_f32().collect(),
                None => vec![[0.5, 0.5]; pos.len()],
            };
            let color = pbr.base_color_factor();
            let image = texture.and_then(|t| image_of(t.texture().source())).map(|img| tinted(&img, color));
            let normal = if normal.len() == pos.len() { normal } else { smooth_normals(&pos, &index) };
            let uv = if uv.len() == pos.len() { uv } else { vec![[0.5, 0.5]; pos.len()] };
            thing.parts.push(Part { pos, normal, uv, index, image, color, rough: pbr.roughness_factor(), metal: pbr.metallic_factor() });
        }
    }
    Ok(thing)
}

/// 絵に色の倍率を掛ける（倍率が 1 なら、そのまま）。
fn tinted(img: &Arc<Image>, color: [f32; 4]) -> Arc<Image> {
    if color.iter().all(|&c| (c - 1.0).abs() < 1e-4) {
        return img.clone();
    }
    let mut out = (**img).clone();
    for px in out.rgba.chunks_exact_mut(4) {
        for k in 0..3 {
            px[k] = to_srgb8(from_srgb8(px[k]) * color[k]);
        }
        px[3] = (px[3] as f32 * color[3]).round().clamp(0.0, 255.0) as u8;
    }
    Arc::new(out)
}

/// URI の中身（data: の base64 か、外のファイル）。
fn uri_bytes(uri: &str, external: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest.split_once(";base64,")?;
        return base64(data);
    }
    external(uri)
}

/// %20 などをもとの文字に。
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// base64 をほどく（空白は飛ばす）。
fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// OBJ を読む。`folder` は .mtl と絵を探す場所。
fn read_obj(bytes: &[u8], folder: &Path) -> Result<Thing, String> {
    let mut reader = std::io::BufReader::new(bytes);
    let (models, materials) = tobj::load_obj_buf(&mut reader, &tobj::GPU_LOAD_OPTIONS, |name| {
        let file = std::fs::File::open(folder.join(name)).map_err(|_| tobj::LoadError::OpenFileFailed)?;
        tobj::load_mtl_buf(&mut std::io::BufReader::new(file))
    })
    .map_err(|e| t!("Could not read the OBJ: {e}"))?;
    let materials = materials.unwrap_or_default();
    let mut pictures: HashMap<String, Option<Arc<Image>>> = HashMap::new();
    let mut thing = Thing::default();
    for model in models {
        let mesh = model.mesh;
        let pos: Vec<[f32; 3]> = mesh.positions.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        if pos.is_empty() {
            continue;
        }
        let index: Vec<u32> = mesh.indices.iter().copied().filter(|&i| (i as usize) < pos.len()).collect();
        let index = index[..index.len() / 3 * 3].to_vec();
        let normal = if mesh.normals.len() == pos.len() * 3 { mesh.normals.chunks_exact(3).map(|n| normalize([n[0], n[1], n[2]])).collect() } else { smooth_normals(&pos, &index) };
        // OBJ の絵の座標は下が 0。glTF と同じく、上を 0 に。
        let uv = if mesh.texcoords.len() == pos.len() * 2 { mesh.texcoords.chunks_exact(2).map(|c| [c[0], 1.0 - c[1]]).collect() } else { vec![[0.5, 0.5]; pos.len()] };
        let mat = mesh.material_id.and_then(|i| materials.get(i));
        let diffuse = mat.and_then(|m| m.diffuse).unwrap_or([0.7, 0.7, 0.7]);
        let alpha = mat.and_then(|m| m.dissolve).unwrap_or(1.0);
        let image = mat.and_then(|m| m.diffuse_texture.clone()).and_then(|name| {
            pictures.entry(name.clone()).or_insert_with(|| std::fs::read(folder.join(name.replace('\\', "/"))).ok().and_then(|b| decode(&b).ok()).map(Arc::new)).clone()
        });
        // 光沢（Ns、0〜1000 くらい）から、粗さを見積もる。
        let rough = mat.and_then(|m| m.shininess).map_or(0.6, |ns| (2.0 / (ns.max(0.0) + 2.0)).sqrt().clamp(0.05, 1.0));
        thing.parts.push(Part { pos, normal, uv, index, image, color: [diffuse[0], diffuse[1], diffuse[2], alpha], rough, metal: 0.0 });
    }
    Ok(thing)
}

/// PNG か JPEG を、RGBA にして、大きすぎれば縮める。
fn decode(bytes: &[u8]) -> Result<Image, String> {
    let (w, h, rgba) = match super::decode_image(bytes)? {
        super::Picture::Image { w, h, rgba, .. } => (w, h, rgba.to_vec()),
        _ => return Err(t!("Could not read this as an image (PNG, JPEG, PSD and SVG are supported)").to_owned()),
    };
    Ok(shrink(Image { w, h, rgba }, MAX_TEXTURE))
}

/// 長いほうの辺が `max` を超える絵を、平均を取って縮める。
fn shrink(img: Image, max: usize) -> Image {
    let long = img.w.max(img.h);
    if long <= max {
        return img;
    }
    let step = long.div_ceil(max);
    let (w, h) = (img.w.div_ceil(step), img.h.div_ceil(step));
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for sy in y * step..((y + 1) * step).min(img.h) {
                for sx in x * step..((x + 1) * step).min(img.w) {
                    let i = (sy * img.w + sx) * 4;
                    for (k, total) in sum.iter_mut().enumerate() {
                        *total += img.rgba[i + k] as u32;
                    }
                    n += 1;
                }
            }
            let o = (y * w + x) * 4;
            for k in 0..4 {
                rgba[o + k] = (sum[k] / n.max(1)) as u8;
            }
        }
    }
    Image { w, h, rgba }
}

// ---- 決まった形の GLB に書く ----

/// 物を、決まった形の GLB（部分ごとに三角形と材質。絵は PNG で中に持つ）にする。
pub(super) fn to_glb(thing: &Thing) -> Result<Vec<u8>, String> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut primitives = Vec::new();
    let mut materials = Vec::new();
    let mut images = Vec::new();
    let mut textures = Vec::new();
    let mut push_view = |bin: &mut Vec<u8>, data: &[u8], target: Option<u32>| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let offset = bin.len();
        bin.extend_from_slice(data);
        let mut view = serde_json::json!({ "buffer": 0, "byteOffset": offset, "byteLength": data.len() });
        if let Some(target) = target {
            view["target"] = target.into();
        }
        views.push(view);
        views.len() - 1
    };
    for part in &thing.parts {
        if part.index.is_empty() {
            continue;
        }
        let (lo, hi) = Thing { parts: vec![Part { pos: part.pos.clone(), ..Part::default() }] }.bounds();
        let v = push_view(&mut bin, bytemuck::cast_slice(&part.pos), Some(34962));
        accessors.push(serde_json::json!({ "bufferView": v, "componentType": 5126, "count": part.pos.len(), "type": "VEC3", "min": lo, "max": hi }));
        let a_pos = accessors.len() - 1;
        let v = push_view(&mut bin, bytemuck::cast_slice(&part.normal), Some(34962));
        accessors.push(serde_json::json!({ "bufferView": v, "componentType": 5126, "count": part.normal.len(), "type": "VEC3" }));
        let a_normal = accessors.len() - 1;
        let v = push_view(&mut bin, bytemuck::cast_slice(&part.uv), Some(34962));
        accessors.push(serde_json::json!({ "bufferView": v, "componentType": 5126, "count": part.uv.len(), "type": "VEC2" }));
        let a_uv = accessors.len() - 1;
        let v = push_view(&mut bin, bytemuck::cast_slice(&part.index), Some(34963));
        accessors.push(serde_json::json!({ "bufferView": v, "componentType": 5125, "count": part.index.len(), "type": "SCALAR" }));
        let a_index = accessors.len() - 1;
        let mut pbr = serde_json::json!({ "baseColorFactor": part.color, "metallicFactor": part.metal, "roughnessFactor": part.rough });
        if let Some(img) = &part.image {
            let png = super::outputs::png_bytes(img.w as u32, img.h as u32, &img.rgba)?;
            let v = push_view(&mut bin, &png, None);
            images.push(serde_json::json!({ "bufferView": v, "mimeType": "image/png" }));
            textures.push(serde_json::json!({ "source": images.len() - 1, "sampler": 0 }));
            pbr["baseColorTexture"] = serde_json::json!({ "index": textures.len() - 1 });
            // 色の倍率は絵に掛けてあるので、1 にする。
            pbr["baseColorFactor"] = serde_json::json!([1.0, 1.0, 1.0, 1.0]);
        }
        materials.push(serde_json::json!({ "pbrMetallicRoughness": pbr, "doubleSided": true }));
        primitives.push(serde_json::json!({ "attributes": { "POSITION": a_pos, "NORMAL": a_normal, "TEXCOORD_0": a_uv }, "indices": a_index, "material": materials.len() - 1 }));
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut json = serde_json::json!({
        "asset": { "version": "2.0", "generator": "PAKENOBA" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": primitives }],
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    if !images.is_empty() {
        json["images"] = images.into();
        json["textures"] = textures.into();
        json["samplers"] = serde_json::json!([{ "magFilter": 9729, "minFilter": 9729, "wrapS": 10497, "wrapT": 10497 }]);
    }
    let mut text = serde_json::to_vec(&json).map_err(|e| e.to_string())?;
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    Ok(out)
}

// ---- 覚えておく ----

static LOADED: Mutex<Option<HashMap<String, Option<Arc<Thing>>>>> = Mutex::new(None);

/// 案件の中の物のファイル（決まった形の GLB）を読む。読んだ物は、中身の印で覚えておく。
pub(super) fn loaded(object: &Object) -> Option<Arc<Thing>> {
    let id = object.file.id().to_owned();
    let mut guard = LOADED.lock().ok()?;
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(found) = map.get(&id) {
        return found.clone();
    }
    let thing = read_gltf(object.file.bytes(), &|_| None).ok().filter(|t| t.triangles() > 0).map(Arc::new);
    if map.len() > 32 {
        map.clear();
    }
    map.insert(id, thing.clone());
    thing
}

// ---- 置く ----

/// 置いた物の部分 1 つ（描く三角形と、絵）。
pub(super) struct PlacedPart {
    pub key: u64,
    pub vertices: Vec<Vertex>,
    pub image: Arc<Image>,
}

/// 物を場面に置いた三角形（部分ごと）と、外接する箱。
pub(super) fn place(thing: &Thing, object: &Object, frame: &Frame, key: &str) -> (Vec<PlacedPart>, ([f32; 3], [f32; 3])) {
    let (lo, hi) = thing.bounds();
    let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let long = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]).max(1e-6);
    let k = object.size.max(0.1) / long;
    let (st, ct) = object.tilt.to_radians().sin_cos();
    let (sy, cy) = object.turn.to_radians().sin_cos();
    // 物の中の向き: 起こす（横の軸 X のまわり）、回す（上の軸 Y のまわり）。
    let rotate = |p: [f32; 3]| {
        let (y, z) = (p[1] * ct - p[2] * st, p[1] * st + p[2] * ct);
        let x = p[0];
        [x * cy + z * sy, y, -x * sy + z * cy]
    };
    // 回したあとの底の真ん中を、決めた場所に。
    let mut rlo = [f32::MAX; 3];
    let mut rhi = [f32::MIN; 3];
    for p in thing.parts.iter().flat_map(|part| &part.pos) {
        let q = rotate([(p[0] - center[0]) * k, (p[1] - center[1]) * k, (p[2] - center[2]) * k]);
        for i in 0..3 {
            rlo[i] = rlo[i].min(q[i]);
            rhi[i] = rhi[i].max(q[i]);
        }
    }
    let shift = [-(rlo[0] + rhi[0]) / 2.0, -rlo[1], -(rlo[2] + rhi[2]) / 2.0];
    // 物の X は場面の横、Z は手前、Y は上。
    let to_world = |q: [f32; 3]| frame.point(q[2] + shift[2] + object.at[2], q[0] + shift[0] + object.at[0], q[1] + shift[1] + object.at[1]);
    let dir_world = |n: [f32; 3]| {
        let f = frame.front;
        let s = frame.side;
        normalize([f[0] * n[2] + s[0] * n[0], n[1], f[2] * n[2] + s[2] * n[0]])
    };
    let mut wlo = [f32::MAX; 3];
    let mut whi = [f32::MIN; 3];
    let mut parts = Vec::new();
    for (i, part) in thing.parts.iter().enumerate() {
        let kind = 6.0 + part.rough.clamp(0.0, 1.0) * 0.45 + if part.metal > 0.5 { 1.0 } else { 0.0 };
        let world: Vec<[f32; 3]> = part.pos.iter().map(|p| to_world(rotate([(p[0] - center[0]) * k, (p[1] - center[1]) * k, (p[2] - center[2]) * k]))).collect();
        for p in &world {
            for j in 0..3 {
                wlo[j] = wlo[j].min(p[j]);
                whi[j] = whi[j].max(p[j]);
            }
        }
        let normals: Vec<[f32; 3]> = part.normal.iter().map(|&n| dir_world(rotate(n))).collect();
        let vertices = part.index.iter().map(|&i| {
            let i = i as usize;
            Vertex { pos: world[i], normal: normals[i], uv: part.uv[i], kind }
        });
        let image = part.image.clone().unwrap_or_else(|| {
            let c = part.color;
            Arc::new(Image { w: 1, h: 1, rgba: vec![to_srgb8(c[0]), to_srgb8(c[1]), to_srgb8(c[2]), (c[3] * 255.0).round().clamp(0.0, 255.0) as u8] })
        });
        parts.push(PlacedPart { key: part_key(key, i), vertices: vertices.collect(), image });
    }
    (parts, (wlo, whi))
}

fn part_key(id: &str, part: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    part.hash(&mut h);
    h.finish()
}

// ---- 数の小道具 ----

const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// 列ごとの 4x4 行列の積（glTF と同じ並び: `m[列][行]`）。
fn mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn transform_point(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

/// 向きを移す（伸び縮みのある行列でも向きが正しくなるよう、逆の転置の代わりに余因子を使う）。
fn transform_dir(m: &[[f32; 4]; 4], n: [f32; 3]) -> [f32; 3] {
    let c = |i: usize| [m[i][0], m[i][1], m[i][2]];
    let (a, b, d) = (c(0), c(1), c(2));
    let cof = [cross(b, d), cross(d, a), cross(a, b)];
    std::array::from_fn(|r| cof[0][r] * n[0] + cof[1][r] * n[1] + cof[2][r] * n[2])
}

fn det3(m: &[[f32; 4]; 4]) -> f32 {
    let c = |i: usize| [m[i][0], m[i][1], m[i][2]];
    let x = cross(c(0), c(1));
    x[0] * m[2][0] + x[1] * m[2][1] + x[2] * m[2][2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 1.0, 0.0] }
}

/// 面の向きを、点ごとに面積で重み付けして平均する。
fn smooth_normals(pos: &[[f32; 3]], index: &[u32]) -> Vec<[f32; 3]> {
    let mut sum = vec![[0.0f32; 3]; pos.len()];
    for t in index.chunks_exact(3) {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let n = cross([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        for &i in t {
            for k in 0..3 {
                sum[i as usize][k] += n[k];
            }
        }
    }
    sum.into_iter().map(normalize).collect()
}

fn from_srgb8(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use pakenoba_core::project::Asset;

    /// 1 辺 2 の立方体の、上の面だけ（2 つの三角形）。
    fn square(color: [f32; 4], image: Option<Image>) -> Thing {
        Thing {
            parts: vec![Part {
                pos: vec![[-1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0], [0.0, -1.0, 0.0]],
                normal: vec![[0.0, 1.0, 0.0]; 5],
                uv: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]],
                index: vec![0, 2, 1, 0, 3, 2, 0, 1, 4],
                image: image.map(Arc::new),
                color,
                rough: 0.4,
                metal: 1.0,
            }],
        }
    }

    #[test]
    fn 決まった形の_glb_に書いて読み戻すと_同じ物になる() {
        let img = Image { w: 2, h: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let thing = square([1.0; 4], Some(img));
        let bytes = to_glb(&thing).unwrap();
        assert!(bytes.starts_with(b"glTF"));
        let back = read_gltf(&bytes, &|_| None).unwrap();
        assert_eq!(back, thing);
        // 絵のない、色だけの物。
        let plain = square([0.2, 0.3, 0.4, 1.0], None);
        assert_eq!(read_gltf(&to_glb(&plain).unwrap(), &|_| None).unwrap(), plain);
    }

    #[test]
    fn gltf_の節の動きと_外のバッファを読む() {
        // 三角形 1 つを、節で x に 10 動かし、2 倍にする。バッファは data: の base64。
        let pos: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let data: &[u8] = bytemuck::cast_slice(&pos);
        let b64 = {
            const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut s = String::new();
            for c in data.chunks(3) {
                let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
                for k in 0..4 {
                    if k <= c.len() {
                        s.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
                    } else {
                        s.push('=');
                    }
                }
            }
            s
        };
        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "children": [1], "translation": [10.0, 0.0, 0.0] }, { "mesh": 0, "scale": [2.0, 2.0, 2.0] }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0] }],
            "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
            "buffers": [{ "byteLength": 36, "uri": format!("data:application/octet-stream;base64,{b64}") }],
        });
        let thing = read_gltf(serde_json::to_string(&json).unwrap().as_bytes(), &|_| None).unwrap();
        assert_eq!(thing.parts.len(), 1);
        assert_eq!(thing.parts[0].pos, vec![[10.0, 0.0, 0.0], [12.0, 0.0, 0.0], [10.0, 2.0, 0.0]]);
        // 向きがなければ、面から求める（+Z）。
        assert!((thing.parts[0].normal[0][2] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn obj_と_mtl_の色を読む() {
        let dir = std::env::temp_dir().join(format!("pakenoba-scene-obj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mtl"), "newmtl red\nKd 0.8 0.1 0.1\nNs 200\n").unwrap();
        let obj = "mtllib a.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl red\nf 1/1 2/2 3/3\n";
        std::fs::write(dir.join("a.obj"), obj).unwrap();
        let thing = read_file(&dir.join("a.obj")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(thing.parts.len(), 1);
        let p = &thing.parts[0];
        assert_eq!(p.color[..3], [0.8, 0.1, 0.1]);
        assert!(p.rough < 0.2);
        // 絵の座標の上下を、glTF にそろえる。
        assert_eq!(p.uv[2], [0.0, 0.0]);
    }

    #[test]
    fn 物は_底の真ん中を場所に置き_長い辺を大きさにそろえる() {
        let thing = square([1.0; 4], None);
        let frame = Frame { front: [0.0, 0.0, 1.0], side: [1.0, 0.0, 0.0], origin: [0.0, 10.0, 0.0] };
        let object = Object { file: Asset::new("a.glb", to_glb(&thing).unwrap(), [0.0, 0.0], ""), at: [5.0, 0.0, 100.0], turn: 0.0, tilt: 0.0, size: 40.0, hidden: false, upper: false };
        let (parts, (lo, hi)) = place(&thing, &object, &frame, "a");
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].vertices.len(), 9);
        assert!((lo[1] - 10.0).abs() < 1e-4 && (hi[1] - 50.0).abs() < 1e-4, "{lo:?} {hi:?}");
        assert!(((lo[0] + hi[0]) / 2.0 - 5.0).abs() < 1e-4);
        assert!(((lo[2] + hi[2]) / 2.0 - 100.0).abs() < 1e-4);
        // 金属で、粗さ 0.4。
        assert!((parts[0].vertices[0].kind - (7.0 + 0.4 * 0.45)).abs() < 1e-5);
        // 90 度回すと、物の +Z（手前）は横（+X）を向く。
        let turned = Object { turn: 90.0, ..object.clone() };
        let (parts, _) = place(&thing, &turned, &frame, "a");
        let n = parts[0].vertices.iter().find(|v| v.pos[1] > 49.0).unwrap();
        assert!(n.normal[1] > 0.99);
        // 色だけの部分は、1 画素の絵。
        assert_eq!((parts[0].image.w, parts[0].image.h), (1, 1));
    }

    #[test]
    fn base64_と_パーセントを_ほどく() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(percent_decode("a%20b.png"), "a b.png");
        assert_eq!(percent_decode("100%"), "100%");
    }
}
