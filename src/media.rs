//! Konwersja zdjęć (biblioteka `image`) oraz filmów i dźwięku (kodeki wbudowane w Windows).

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use windows::Media::MediaProperties::{AudioEncodingQuality, MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};
use windows::core::HSTRING;

use crate::shell;

pub fn is_image(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
}

pub fn is_video(ext: &str) -> bool {
    matches!(ext, "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v")
}

pub fn is_audio(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "flac" | "m4a" | "aac" | "wma" | "ogg")
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Png,
    Jpg,
    Webp,
    /// zmniejszone tak, by dłuższy bok miał najwyżej 1920 px
    Smaller,
    Mp4,
    Mp3,
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn encode(picture: &DynamicImage, format: ImageFormat, quality: u8) -> anyhow::Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    if format == ImageFormat::Jpeg {
        // JPEG nie ma przezroczystości, więc kładziemy obraz na białym
        let rgba = picture.to_rgba8();
        let flat = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let p = rgba.get_pixel(x, y).0;
            let mix = |c: u8| ((u32::from(c) * u32::from(p[3]) + 255 * (255 - u32::from(p[3]))) / 255) as u8;
            image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
        });
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(&flat)?;
    } else {
        picture.write_to(&mut out, format)?;
    }
    Ok(out.into_inner())
}

fn save_new(dir: &Path, name: &str, ext: &str, data: &[u8]) -> anyhow::Result<PathBuf> {
    let path = shell::free_name(dir, name, ext);
    std::io::Write::write_all(&mut std::fs::File::create_new(&path)?, data)?;
    Ok(path)
}

/// Tworzy nowy plik obok oryginału; oryginału nie rusza.
pub fn convert(source: &Path, target: Target) -> anyhow::Result<PathBuf> {
    let dir = source.parent().context("Brak folderu.")?;
    if matches!(target, Target::Mp4 | Target::Mp3) {
        return transcode(source, &stem(source), target, None);
    }
    let picture = image::open(source).context("Nie umiem otworzyć tego obrazu.")?;
    let (picture, format, ext, name) = match target {
        Target::Png => (picture, ImageFormat::Png, "png", stem(source)),
        Target::Jpg => (picture, ImageFormat::Jpeg, "jpg", stem(source)),
        Target::Webp => (DynamicImage::ImageRgba8(picture.to_rgba8()), ImageFormat::WebP, "webp", stem(source)),
        _ => {
            let small = if picture.width().max(picture.height()) > 1920 {
                picture.resize(1920, 1920, FilterType::Lanczos3)
            } else {
                picture
            };
            let format = ImageFormat::from_path(source).unwrap_or(ImageFormat::Png);
            let format = if format == ImageFormat::Jpeg { format } else { ImageFormat::Png };
            let ext = if format == ImageFormat::Jpeg { "jpg" } else { "png" };
            (small, format, ext, format!("{} (mniejsze)", stem(source)))
        }
    };
    save_new(dir, &name, ext, &encode(&picture, format, 90)?)
}

/// Wersja pliku mieszcząca się w limicie (np. na Discorda). Mały plik zwraca bez zmian.
pub fn shrink(source: &Path, limit: u64) -> anyhow::Result<PathBuf> {
    if std::fs::metadata(source)?.len() <= limit {
        return Ok(source.to_path_buf());
    }
    let ext = source.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let dir = source.parent().context("Brak folderu.")?;
    let name = format!("{} (discord)", stem(source));
    if is_video(&ext) || is_audio(&ext) {
        return transcode(source, &name, Target::Mp4, Some(limit));
    }
    ensure!(is_image(&ext), "Ten typ pliku nie da się zmniejszyć. Spakuj go albo wyślij link.");
    let mut picture = image::open(source)?;
    for _ in 0..8 {
        for quality in [88, 75, 60] {
            let data = encode(&picture, ImageFormat::Jpeg, quality)?;
            if data.len() as u64 <= limit {
                return save_new(dir, &name, "jpg", &data);
            }
        }
        picture = picture.resize(picture.width() * 3 / 4, picture.height() * 3 / 4, FilterType::Lanczos3);
    }
    bail!("Nie udało się zmieścić w limicie.")
}

/// Film lub dźwięk przez Windows Media Foundation. Z limitem dobiera przepływność do długości.
fn transcode(source: &Path, name: &str, target: Target, limit: Option<u64>) -> anyhow::Result<PathBuf> {
    shell::init_com();
    let ext = source.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let audio_only = target == Target::Mp3 || is_audio(&ext);
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(source.as_os_str()))?.join()?;
    let profile = if audio_only {
        MediaEncodingProfile::CreateMp3(AudioEncodingQuality::Medium)?
    } else {
        MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD720p)?
    };
    if let Some(limit) = limit {
        let props = file.Properties()?;
        let ticks = if audio_only {
            props.GetMusicPropertiesAsync()?.join()?.Duration()?.Duration
        } else {
            props.GetVideoPropertiesAsync()?.join()?.Duration()?.Duration
        };
        ensure!(ticks > 0, "Nie znam długości tego pliku.");
        // 8% zapasu na nagłówki i wahania kodera
        let total = (limit as f64 * 8.0 * 0.92 / (ticks as f64 / 1e7)) as u32;
        if audio_only {
            ensure!(total >= 48_000, "Nagranie jest za długie na ten limit.");
            profile.Audio()?.SetBitrate(total.min(192_000))?;
        } else {
            let sound = 96_000;
            ensure!(total > sound + 120_000, "Film jest za długi na ten limit. Wybierz większy.");
            profile.Audio()?.SetBitrate(sound)?;
            profile.Video()?.SetBitrate((total - sound).min(6_000_000))?;
        }
    }
    let folder = source.parent().context("Brak folderu.")?;
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder.as_os_str()))?.join()?;
    let suffix = if audio_only { "mp3" } else { "mp4" };
    let made = folder
        .CreateFileAsync(&HSTRING::from(format!("{name}.{suffix}")), CreationCollisionOption::GenerateUniqueName)?
        .join()?;
    let path = PathBuf::from(made.Path()?.to_os_string());
    let done = (|| -> anyhow::Result<()> {
        let prepared = MediaTranscoder::new()?.PrepareFileTranscodeAsync(&file, &made, &profile)?.join()?;
        ensure!(prepared.CanTranscode()?, "Windows nie ma kodeka do tego pliku.");
        prepared.TranscodeAsync()?.join()?;
        Ok(())
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_convert_and_fit_the_limit() {
        let dir = std::env::temp_dir().join(format!("lx-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let noise = image::RgbaImage::from_fn(2400, 600, |x, y| {
            image::Rgba([(x * 7 + y * 13) as u8, (x * y) as u8, (x ^ y) as u8, 255])
        });
        let source = dir.join("szum.png");
        noise.save(&source).unwrap();
        for (target, ext) in [(Target::Jpg, "jpg"), (Target::Webp, "webp"), (Target::Smaller, "png")] {
            let made = convert(&source, target).unwrap();
            assert_eq!(made.extension().unwrap(), ext);
            assert!(image::open(&made).unwrap().width() <= 2400);
        }
        let limit = 60_000;
        let small = shrink(&source, limit).unwrap();
        assert!(std::fs::metadata(&small).unwrap().len() <= limit && small != source && source.exists());
        assert_eq!(shrink(&small, limit).unwrap(), small);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn audio_becomes_mp3_with_windows_codecs() {
        let dir = std::env::temp_dir().join(format!("lx-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // sekunda ciszy w WAV: 44,1 kHz, 16 bitów, mono
        let data = vec![0u8; 88_200];
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        for v in [1u16, 1] {
            wav.extend(v.to_le_bytes());
        }
        wav.extend(44_100u32.to_le_bytes());
        wav.extend(88_200u32.to_le_bytes());
        for v in [2u16, 16] {
            wav.extend(v.to_le_bytes());
        }
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(&data);
        std::fs::write(dir.join("cisza.wav"), wav).unwrap();
        let made = convert(&dir.join("cisza.wav"), Target::Mp3).unwrap();
        assert!(made.extension().unwrap() == "mp3" && std::fs::metadata(made).unwrap().len() > 1000);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod video {
    /// LX_VIDEO=plik.mp4 cargo test video_fits -- --ignored --nocapture
    #[test]
    #[ignore]
    fn video_fits_the_limit() {
        let source = std::path::PathBuf::from(std::env::var("LX_VIDEO").unwrap());
        let limit = std::fs::metadata(&source).unwrap().len() * 6 / 10;
        let made = super::shrink(&source, limit).unwrap();
        let size = std::fs::metadata(&made).unwrap().len();
        println!("limit {limit}, wyszło {size}");
        assert!(size <= limit && size > limit / 5);
    }
}
