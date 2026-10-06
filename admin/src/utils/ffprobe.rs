use std::process::Command;
use serde_json::Value;

#[allow(dead_code)]
#[derive(Debug)]
pub struct VideoMetadata {
    pub duration_seconds: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps: Option<f64>,
}

#[allow(dead_code)]
pub fn extract_metadata(video_path: &str) -> Result<VideoMetadata, String> {
    let output = Command::new("ffprobe")
        .args(&[
            "-v", "quiet",
            "-print_format", "json",
            "-show_format",
            "-show_streams",
            video_path,
        ])
        .output()
        .map_err(|e| format!("Failed to execute ffprobe: {}", e))?;

    if !output.status.success() {
        return Err(format!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Failed to parse ffprobe output: {}", e))?;

    // Extract video stream
    let video_stream = json["streams"]
        .as_array()
        .and_then(|streams| {
            streams.iter().find(|s| s["codec_type"] == "video")
        });

    let duration_seconds = json["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok());

    let width = video_stream
        .and_then(|s| s["width"].as_i64())
        .map(|w| w as i32);

    let height = video_stream
        .and_then(|s| s["height"].as_i64())
        .map(|h| h as i32);

    // Extract FPS from r_frame_rate (e.g., "30/1" or "30000/1001")
    let fps = video_stream
        .and_then(|s| s["r_frame_rate"].as_str())
        .and_then(|fps_str| {
            let parts: Vec<&str> = fps_str.split('/').collect();
            if parts.len() == 2 {
                let num: f64 = parts[0].parse().ok()?;
                let den: f64 = parts[1].parse().ok()?;
                Some(num / den)
            } else {
                None
            }
        });

    Ok(VideoMetadata {
        duration_seconds,
        width,
        height,
        fps,
    })
}
