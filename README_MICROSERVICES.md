# Subtitless on Video - Микросервисная архитектура

Система автоматического наложения субтитров на видео с использованием AI транскрипции.

## 🏗️ Архитектура

### Микросервисы:
- **subtitless-web** - Веб-приложение (Rust/Axum) с фронтендом и API
- **whisper-service** - AI транскрипция с GPU поддержкой (C++/CUDA)
- **video-overlay** - Наложение субтитров на видео (C++/FFmpeg)
- **postgres** - База данных для заданий и настроек
- **rabbitmq** - Координация между сервисами

### Очереди RabbitMQ:
- `whisper_tasks` → `whisper_results`
- `video_overlay_queue` → `video_overlay_results`

## 🚀 Запуск

### Предварительные требования:
- Docker & Docker Compose
- NVIDIA Docker (для GPU) - опционально

### Запуск всех сервисов:
```bash
docker-compose up -d
```

### Проверка статуса:
```bash
docker-compose ps
```

## 📊 Мониторинг

- **Веб-интерфейс**: http://localhost:3000
- **RabbitMQ Management**: http://localhost:15672
  - Логин: `subtitless`
  - Пароль: `subtitless123`

## 🎯 Использование

1. Откройте http://localhost:3000
2. Загрузите видео файл
3. Запустите транскрипцию
4. Настройте субтитры
5. Скачайте готовое видео

## ⚙️ GPU Поддержка

Для работы с NVIDIA GPU добавьте в docker-compose.yml:

```yaml
services:
  whisper-service:
    runtime: nvidia
    environment:
      - NVIDIA_VISIBLE_DEVICES=all
```

## 🗂️ Структура проекта

```
├── src/                    # Rust веб-приложение
├── whisper-worker/         # Whisper GPU сервис
├── video_overlay_service.cpp # FFmpeg сервис
├── docker-compose.yml      # Оркестрация
├── migrations/            # Схема БД
└── templates/            # HTML шаблоны
```

## 🛠️ Разработка

### Сборка отдельных сервисов:
```bash
# Только веб-приложение
docker-compose build subtitless-web

# Только Whisper сервис
docker-compose build whisper-service

# Только видео сервис
docker-compose build video-overlay
```

### Логи сервисов:
```bash
docker-compose logs -f subtitless-web
docker-compose logs -f whisper-service
docker-compose logs -f video-overlay
```

## 🔧 Конфигурация

Переменные окружения в docker-compose.yml:
- `DATABASE_URL` - подключение к PostgreSQL
- `RABBITMQ_URL` - подключение к RabbitMQ
- `MAX_FILE_SIZE` - максимальный размер файла
- `CUDA_VISIBLE_DEVICES` - GPU для Whisper

## 📋 API Endpoints

- `POST /api/upload` - загрузка видео
- `POST /api/transcribe` - запуск транскрипции
- `POST /api/subtitle` - наложение субтитров
- `GET /api/jobs/{id}` - статус задания
- `GET /api/fonts` - список шрифтов

## 🚨 Устранение неполадок

### Проверка подключения к RabbitMQ:
```bash
docker exec -it subtitless-rabbitmq rabbitmq-diagnostics ping
```

### Проверка очередей:
```bash
docker exec -it subtitless-rabbitmq rabbitmqctl list_queues
```

### Проверка GPU:
```bash
docker exec -it subtitless_whisper-service_1 nvidia-smi
```

## 🔄 Backup и восстановление

### Backup базы данных:
```bash
docker exec subtitless-postgres pg_dump -U postgres subtitless > backup.sql
```

### Восстановление:
```bash
docker exec -i subtitless-postgres psql -U postgres subtitless < backup.sql
```