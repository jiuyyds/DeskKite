use std::time::Instant;

use serde::Serialize;
use windows::Graphics::Imaging::BitmapDecoder;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

#[derive(Debug, Clone, Serialize)]
pub struct OcrRecognitionResult {
    pub text: String,
    pub language: String,
    pub line_count: usize,
    pub elapsed_ms: u64,
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

fn join_ocr_words(words: &[String]) -> String {
    let mut out = String::new();
    for w in words {
        if w.is_empty() {
            continue;
        }
        if let (Some(prev_last), Some(next_first)) = (out.chars().last(), w.chars().next()) {
            if !is_cjk(prev_last) && !is_cjk(next_first) && !prev_last.is_whitespace() {
                out.push(' ');
            }
        }
        out.push_str(w);
    }
    out
}

/// Performs offline hardware-accelerated OCR on PNG/JPEG image bytes using native Windows WinRT
/// `Windows.Media.Ocr` (supports Chinese, English, Japanese, etc. with zero external dependencies).
pub fn recognize_png_bytes(image_bytes: &[u8]) -> Result<OcrRecognitionResult, String> {
    if image_bytes.is_empty() {
        return Err("空图片数据，无法识别".to_string());
    }
    let started = Instant::now();

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| format!("InMemoryRandomAccessStream failed: {e}"))?;
    let writer = DataWriter::CreateDataWriter(&stream)
        .map_err(|e| format!("DataWriter creation failed: {e}"))?;
    writer
        .WriteBytes(image_bytes)
        .map_err(|e| format!("DataWriter::WriteBytes failed: {e}"))?;
    writer
        .StoreAsync()
        .map_err(|e| format!("DataWriter::StoreAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("DataWriter::StoreAsync wait failed: {e}"))?;
    writer
        .FlushAsync()
        .map_err(|e| format!("DataWriter::FlushAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("DataWriter::FlushAsync wait failed: {e}"))?;
    let _ = writer.DetachStream();
    stream
        .Seek(0)
        .map_err(|e| format!("stream.Seek(0) failed: {e}"))?;

    let decoder = BitmapDecoder::CreateAsync(&stream)
        .map_err(|e| format!("BitmapDecoder::CreateAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("BitmapDecoder decode failed: {e}"))?;
    let bitmap = decoder
        .GetSoftwareBitmapAsync()
        .map_err(|e| format!("GetSoftwareBitmapAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("GetSoftwareBitmap wait failed: {e}"))?;

    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(eng) => eng,
        Err(_) => {
            let langs = OcrEngine::AvailableRecognizerLanguages()
                .map_err(|e| format!("获取系统 OCR 语言包失败: {e}"))?;
            let count = langs.Size().unwrap_or(0);
            if count == 0 {
                return Err("系统未安装任何 Windows OCR 语言包".to_string());
            }
            let first = langs
                .GetAt(0)
                .map_err(|e| format!("读取 OCR 语言包失败: {e}"))?;
            OcrEngine::TryCreateFromLanguage(&first)
                .map_err(|e| format!("初始化 Windows OCR 引擎失败: {e}"))?
        }
    };

    let language = engine
        .RecognizerLanguage()
        .ok()
        .and_then(|l| l.LanguageTag().ok())
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|| "auto".to_string());

    let ocr_res = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("OCR 识别失败: {e}"))?;

    let lines_vec = ocr_res
        .Lines()
        .map_err(|e| format!("读取 OCR 结果行失败: {e}"))?;
    let line_count = lines_vec.Size().unwrap_or(0) as usize;
    let mut formatted_lines = Vec::with_capacity(line_count);

    for i in 0..line_count {
        if let Ok(line) = lines_vec.GetAt(i as u32) {
            if let Ok(words_vec) = line.Words() {
                let wc = words_vec.Size().unwrap_or(0);
                let mut words = Vec::with_capacity(wc as usize);
                for j in 0..wc {
                    if let Ok(w) = words_vec.GetAt(j) {
                        if let Ok(t) = w.Text() {
                            words.push(t.to_string_lossy());
                        }
                    }
                }
                let joined = join_ocr_words(&words);
                if !joined.is_empty() {
                    formatted_lines.push(joined);
                }
            }
        }
    }

    Ok(OcrRecognitionResult {
        text: formatted_lines.join("\n"),
        language,
        line_count: formatted_lines.len(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_cjk_without_extra_spaces_and_keeps_latin_spaces() {
        let words: Vec<String> = vec!["你好", "世界", "SteedDesk", "v0.2.3", "测试"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(join_ocr_words(&words), "你好世界SteedDesk v0.2.3测试");
    }

    #[test]
    fn initializes_winrt_ocr_and_processes_valid_png() {
        // Build a minimal valid 64x32 white PNG using Windows DIB->PNG helper from freedesk-core
        let w = 64u32;
        let h = 32u32;
        let mut dib = vec![0u8; 40 + (w * h * 4) as usize];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        dib[8..12].copy_from_slice(&(h as i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        for b in &mut dib[40..] {
            *b = 255;
        }
        let (png_bytes, _, _) = freedesk_windows_clipboard::image_codec::dib_to_png(&dib).unwrap();
        let res = recognize_png_bytes(&png_bytes).expect("WinRT OCR should run cleanly");
        assert!(!res.language.is_empty());
        eprintln!(
            "WinRT OCR smoke test OK: lang={} elapsed={}ms",
            res.language, res.elapsed_ms
        );
    }
}
