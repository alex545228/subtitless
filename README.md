# Subtitles on Video Service

Rust-based service for automatically adding subtitles to videos using Whisper AI transcription.

## Features

- 🎬 **Video Upload**: Support for all major video formats and resolutions
- 🎤 **AI Transcription**: Powered by OpenAI's Whisper for accurate speech-to-text
- ✨ **Custom Styling**: Multiple font options with customizable colors, outlines, and shadows
- 🎨 **Social Media Ready**: Optimized for Reels, TikTok, and other social platforms
- 📱 **Web Interface**: Easy-to-use web UI for video upload and processing
- 🔧 **Admin Panel**: Font management and system monitoring
- 🚀 **API Access**: RESTful API for programmatic access
- 🐳 **Docker Ready**: Fully containerized deployment

## Quick Start

### Using Docker Compose (Recommended)

1. Clone the repository:
```bash
git clone <your-repo>
cd subtitless_on_video
```

2. Start the services:
```bash
docker-compose up -d
```

3. Access the application:
- Web Interface: http://localhost:3000
- Admin Panel: http://localhost:3000/admin

### Manual Setup

1. **Prerequisites**:
   - Rust 1.75+
   - PostgreSQL
   - FFmpeg
   - Whisper CLI

2. **Install dependencies**:
```bash
# Ubuntu/Debian
sudo apt update
sudo apt install ffmpeg postgresql-client
pip install openai-whisper

# macOS
brew install ffmpeg postgresql
pip install openai-whisper

# Windows
# Install FFmpeg from https://ffmpeg.org/download.html
# Install PostgreSQL from https://www.postgresql.org/download/
# Install Whisper: pip install openai-whisper
```

3. **Database setup**:
```bash
createdb subtitless
```

4. **Environment configuration**:
```bash
cp .env.example .env
# Edit .env with your settings
```

5. **Run the application**:
```bash
cargo run
```

## API Documentation

### Upload Video
```bash
POST /api/upload
Content-Type: multipart/form-data

# Form data:
# video: <video file>
```

### Start Transcription
```bash
POST /api/transcribe
Content-Type: application/json

{
  "job_id": "uuid"
}
```

### Add Subtitles
```bash
POST /api/subtitle
Content-Type: application/json

{
  "video_id": "uuid",
  "font_id": "uuid",
  "subtitle_settings": {
    "font_size": 24.0,
    "position_y": 0.2,
    "max_words_per_line": 8,
    "max_lines": 2,
    "background_opacity": 0.7,
    "animation_style": "FadeIn"
  }
}
```

### Process Video with JSON Transcription
```bash
POST /api/process
Content-Type: application/json

{
  "video_id": "uuid",
  "font_id": "uuid",
  "transcription_json": {
    "segments": [
      {
        "start": 0.0,
        "end": 3.5,
        "text": "Hello world!",
        "confidence": 0.95
      }
    ],
    "language": "en"
  },
  "subtitle_settings": {
    "font_size": 24.0,
    "position_y": 0.2,
    "max_words_per_line": 8,
    "max_lines": 2,
    "background_opacity": 0.7,
    "animation_style": "FadeIn"
  }
}
```

### Get Job Status
```bash
GET /api/jobs/{job_id}
```

### List Fonts
```bash
GET /api/fonts
```

## Font Management

### Upload Font (Admin)
```bash
POST /admin/fonts/upload
Content-Type: multipart/form-data

# Form data:
# font_file: <.ttf/.otf/.woff/.woff2 file>
# font_config: {
#   "name": "My Custom Font",
#   "font_family": "CustomFont, sans-serif",
#   "font_style": "normal",
#   "font_weight": 600,
#   "color": "#FFFFFF",
#   "outline_color": "#000000",
#   "outline_width": 2.0
# }
```

## Configuration

### Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `HOST` | `0.0.0.0` | Server bind address |
| `PORT` | `3000` | Server port |
| `DATABASE_URL` | `postgres://...` | PostgreSQL connection string |
| `UPLOADS_DIR` | `uploads` | Directory for uploaded videos |
| `OUTPUT_DIR` | `output` | Directory for processed videos |
| `TEMP_DIR` | `temp` | Temporary files directory |
| `FONTS_DIR` | `fonts` | Font files directory |
| `WHISPER_MODEL_PATH` | `models/whisper` | Whisper model directory |
| `MAX_FILE_SIZE` | `1073741824` | Max upload size (1GB) |
| `RUST_LOG` | `info` | Logging level |

### Subtitle Settings

```json
{
  "font_size": 24.0,
  "position_y": 0.2,          // 0.0 = top, 1.0 = bottom
  "max_words_per_line": 8,
  "max_lines": 2,
  "background_opacity": 0.7,   // 0.0 = transparent, 1.0 = opaque
  "animation_style": "FadeIn"  // "None", "FadeIn", "SlideUp", "TypeWriter"
}
```

## Architecture

```
┌─────────────────┐    ┌─────────────────┐    ┌─────────────────┐
│   Web Frontend  │    │   Admin Panel   │    │   REST API      │
└─────────┬───────┘    └─────────┬───────┘    └─────────┬───────┘
          │                      │                      │
          └──────────────────────┼──────────────────────┘
                                 │
         ┌─────────────────────────┴─────────────────────────┐
         │              Axum Web Server                      │
         └─────────────────────────┬─────────────────────────┘
                                   │
    ┌──────────────────────────────┼──────────────────────────────┐
    │                              │                              │
┌───▼───────────┐    ┌─────────────▼─────────────┐    ┌──────────▼────┐
│ Font Service  │    │    Transcription Service  │    │ Video Service │
│               │    │        (Whisper)          │    │   (FFmpeg)    │
└───────────────┘    └───────────────────────────┘    └───────────────┘
                                   │
                     ┌─────────────▼─────────────┐
                     │      PostgreSQL DB       │
                     └───────────────────────────┘
```

## Development

### Building
```bash
cargo build
```

### Testing
```bash
cargo test
```

### Database Migrations
```bash
# Run migrations
sqlx migrate run

# Create new migration
sqlx migrate add migration_name
```

### Docker Build
```bash
docker build -t subtitless-video .
```

## Production Deployment

### Docker Compose Production
```bash
# Use production docker-compose
docker-compose -f docker-compose.prod.yml up -d
```

### Kubernetes
See `k8s/` directory for Kubernetes manifests.

### Monitoring
- Health check endpoint: `GET /health`
- Metrics endpoint: `GET /metrics` (if enabled)

## Troubleshooting

### Common Issues

1. **FFmpeg not found**:
   ```bash
   # Install FFmpeg
   sudo apt install ffmpeg  # Ubuntu/Debian
   brew install ffmpeg      # macOS
   ```

2. **Whisper not found**:
   ```bash
   pip install openai-whisper
   ```

3. **Database connection failed**:
   - Ensure PostgreSQL is running
   - Check DATABASE_URL in .env
   - Verify database exists

4. **Large file uploads failing**:
   - Increase MAX_FILE_SIZE in .env
   - Check disk space in uploads directory

### Logs
```bash
# View logs
docker-compose logs -f subtitless

# Increase log verbosity
export RUST_LOG=debug
```

## Contributing

1. Fork the repository
2. Create a feature branch
3. Make your changes
4. Add tests
5. Submit a pull request

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## Acknowledgments

- OpenAI Whisper for speech recognition
- FFmpeg for video processing
- Rust community for excellent crates