# Whisper.cpp Service

Сервис транскрипции аудио/видео на основе whisper.cpp для высокопроизводительного распознавания речи.

## Установка на Windows

### Автоматическая установка

Запустите скрипт установки:
```bash
setup.bat
```

### Ручная установка

1. **Установите зависимости:**
   - Git: https://git-scm.com/download/win
   - MinGW-w64: https://www.mingw-w64.org/downloads/
   - FFmpeg: https://ffmpeg.org/download.html
   - Python 3.8+: https://www.python.org/downloads/

2. **Установите yt-dlp:**
   ```bash
   pip install yt-dlp
   ```

3. **Клонируйте и соберите whisper.cpp:**
   ```bash
   git clone https://github.com/ggerganov/whisper.cpp.git
   cd whisper.cpp
   make
   ```

4. **Скачайте модель:**
   ```bash
   cd models
   bash ./download-ggml-model.sh large
   ```

5. **Соберите сервис:**
   ```bash
   make
   ```

## Быстрый старт

```bash
# 1. Установка (только первый раз)
setup.bat

# 2. Сборка сервиса
make

# 3. Запуск сервиса
make run

# 4. Тестирование (в другом терминале)
curl http://localhost:5000/health
```

## Тестирование с видео "Новости"

```bash
curl -X POST http://localhost:5000/transcribe \
  -H "Content-Type: application/json" \
  -d '{
    "video_url": "../core/Tests_video/Новости 20.02.2025.mp4",
    "language": "ru"
  }'
```
