//! 動画（MP4、H.264）の書き出し。
//!
//! H.264 のエンコーダーは、Windows に入っている Media Foundation のものを使う（エンコーダーの特許の扱いも、
//! OS の側で済んでいる）。ほかの OS では書き出せない（`available` が偽）。
//! コマは RGBA（不透明）で受け取り、NV12（BT.709、16〜235）に直してから渡す。MP4 にまとめるのも Media Foundation。

/// MP4 を書き出せるか（Windows だけ）。
pub(super) fn available() -> bool {
    cfg!(windows)
}

/// 1 秒あたりの平均のビット数の目安（画素の数に比例。1280 × 720、30 コマで 8 Mbps ほど）。
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn bitrate(w: u32, h: u32, fps: u32) -> u32 {
    let bits = w as f64 * h as f64 * fps as f64 * 0.29;
    bits.clamp(2_000_000.0, 40_000_000.0) as u32
}

/// RGBA（不透明として扱う）を、NV12（Y の面と、U と V を交互に並べた半分の大きさの面）にする。BT.709、16〜235。
/// `w` と `h` は偶数。
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn nv12(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; w * h + w * h / 2];
    let (y_plane, uv_plane) = out.split_at_mut(w * h);
    let px = |x: usize, y: usize| {
        let p = &rgba[(y * w + x) * 4..][..3];
        [p[0] as f32, p[1] as f32, p[2] as f32]
    };
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = px(x, y);
            y_plane[y * w + x] = (16.0 + (0.2126 * r + 0.7152 * g + 0.0722 * b) * 219.0 / 255.0).round().clamp(16.0, 235.0) as u8;
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            // 2 × 2 の平均から、色差を出す。
            let mut sum = [0.0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = px(2 * x + dx, 2 * y + dy);
                for k in 0..3 {
                    sum[k] += p[k] / 4.0;
                }
            }
            let [r, g, b] = sum;
            let yy = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let u = 128.0 + (b - yy) / 1.8556 * 224.0 / 255.0;
            let v = 128.0 + (r - yy) / 1.5748 * 224.0 / 255.0;
            uv_plane[y * w + 2 * x] = u.round().clamp(16.0, 240.0) as u8;
            uv_plane[y * w + 2 * x + 1] = v.round().clamp(16.0, 240.0) as u8;
        }
    }
    out
}

#[cfg(windows)]
pub(super) use windows_mp4::Writer;

#[cfg(not(windows))]
pub(super) use other::Writer;

#[cfg(not(windows))]
mod other {
    use pakenoba_i18n::t;

    /// Windows のほかでは書き出せない。
    pub(in super::super) struct Writer;

    impl Writer {
        pub(in super::super) fn create(_path: &std::path::Path, _w: u32, _h: u32, _fps: u32) -> Result<Writer, String> {
            Err(t!("MP4 can be saved only on Windows. Save a GIF instead.").to_owned())
        }

        pub(in super::super) fn push(&mut self, _rgba: &[u8]) -> Result<(), String> {
            Ok(())
        }

        pub(in super::super) fn finish(self) -> Result<(), String> {
            Ok(())
        }
    }
}

#[cfg(windows)]
mod windows_mp4 {
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::{GUID, PCWSTR};

    /// Media Foundation の Sink Writer で、H.264 の MP4 を書く。作ったスレッドで使い、そのスレッドで `finish` する。
    pub(in super::super) struct Writer {
        writer: IMFSinkWriter,
        stream: u32,
        w: u32,
        h: u32,
        /// 1 コマの長さ（100 ナノ秒）。
        duration: i64,
        frame: i64,
        /// このスレッドで COM を始めたか（終わりに閉じる）。
        com: bool,
    }

    fn err(e: windows::core::Error) -> String {
        format!("Media Foundation: {e}")
    }

    /// 映像の形（主な型、細かい型、大きさ、コマの速さ、色の決まり）を書いた型。
    unsafe fn video_type(subtype: &GUID, w: u32, h: u32, fps: u32) -> windows::core::Result<IMFMediaType> {
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            Ok(t)
        }
    }

    /// Sink Writer を作り、H.264 の出力と NV12 の入力を決めて、書きはじめる。
    unsafe fn open(path: &std::path::Path, w: u32, h: u32, fps: u32) -> windows::core::Result<Writer> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            // 書き出すだけなので、実時間に合わせて待たない。GPU のエンコーダーがあれば使う。
            attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let writer = MFCreateSinkWriterFromURL(PCWSTR(wide.as_ptr()), None::<&IMFByteStream>, &attributes)?;
            let out = video_type(&MFVideoFormat_H264, w, h, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, super::bitrate(w, h, fps))?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            let stream = writer.AddStream(&out)?;
            let input = video_type(&MFVideoFormat_NV12, w, h, fps)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
            writer.SetInputMediaType(stream, &input, None::<&IMFAttributes>)?;
            writer.BeginWriting()?;
            Ok(Writer { writer, stream, w, h, duration: 10_000_000 / fps.max(1) as i64, frame: 0, com: false })
        }
    }

    impl Writer {
        /// `path` に書きはじめる。`w` と `h` は偶数。
        pub(in super::super) fn create(path: &std::path::Path, w: u32, h: u32, fps: u32) -> Result<Writer, String> {
            // すでに別の形で COM を始めたスレッドでも、そのまま使う（RPC_E_CHANGED_MODE は失敗にしない）。
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let made = unsafe { open(path, w, h, fps) };
            match made {
                Ok(mut writer) => {
                    writer.com = com;
                    Ok(writer)
                }
                Err(e) => {
                    unsafe {
                        let _ = MFShutdown();
                        if com {
                            CoUninitialize();
                        }
                    }
                    Err(err(e))
                }
            }
        }

        /// 1 コマ足す（RGBA、`w` × `h`、不透明）。
        pub(in super::super) fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
            let data = super::nv12(self.w as usize, self.h as usize, rgba);
            unsafe {
                let buffer = MFCreateMemoryBuffer(data.len() as u32).map_err(err)?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                buffer.Lock(&mut ptr, None, None).map_err(err)?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
                buffer.Unlock().map_err(err)?;
                buffer.SetCurrentLength(data.len() as u32).map_err(err)?;
                let sample = MFCreateSample().map_err(err)?;
                sample.AddBuffer(&buffer).map_err(err)?;
                sample.SetSampleTime(self.frame * self.duration).map_err(err)?;
                sample.SetSampleDuration(self.duration).map_err(err)?;
                self.writer.WriteSample(self.stream, &sample).map_err(err)?;
            }
            self.frame += 1;
            Ok(())
        }

        /// 書き終える（MP4 の目次を書いて閉じる）。
        pub(in super::super) fn finish(self) -> Result<(), String> {
            let Writer { writer, com, .. } = self;
            let result = unsafe { writer.Finalize() }.map_err(err);
            drop(writer);
            unsafe {
                let _ = MFShutdown();
                if com {
                    CoUninitialize();
                }
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12は_白が235_黒が16_灰色の色差は128() {
        let (w, h) = (4, 2);
        let mut rgba = Vec::new();
        for i in 0..w * h {
            let v = if i % 2 == 0 { 255 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
        let out = nv12(w, h, &rgba);
        assert_eq!(out.len(), w * h * 3 / 2);
        assert_eq!(out[0], 235);
        assert_eq!(out[1], 16);
        // 白と黒の平均は灰色。色差は真ん中。
        assert!(out[w * h..].iter().all(|&c| (c as i32 - 128).abs() <= 1), "{:?}", &out[w * h..]);
    }

    #[test]
    fn nv12は_赤の色差がvに出る() {
        let rgba = [255u8, 0, 0, 255].repeat(4);
        let out = nv12(2, 2, &rgba);
        let (u, v) = (out[4], out[5]);
        assert!(v > 200 && u < 128, "u {u} v {v}");
    }

    #[test]
    fn ビットレートは大きさに比例し_上下を超えない() {
        assert!(bitrate(1280, 720, 30) > bitrate(960, 540, 30));
        assert!(bitrate(16, 16, 1) >= 2_000_000);
        assert!(bitrate(8000, 8000, 60) <= 40_000_000);
    }
}
