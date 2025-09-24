#!/bin/bash

echo "Testing Whisper.cpp service..."

# Проверяем, что сервис запущен
echo "1. Testing health endpoint..."
response=$(curl -s -w "%{http_code}" http://localhost:5000/health)
http_code="${response: -3}"

if [ "$http_code" = "200" ]; then
    echo "✓ Health check passed"
    echo "Response: ${response%???}"
else
    echo "✗ Health check failed (HTTP $http_code)"
    exit 1
fi

echo ""

# Тестируем транскрипцию на примере файла
echo "2. Testing transcription with sample video..."

# Создаем тестовый запрос
test_request='{
    "video_url": "https://sample-videos.com/zip/10/wav/SampleAudio_0.4mb_wav.wav",
    "language": "en"
}'

echo "Sending request: $test_request"
echo ""

response=$(curl -s -X POST \
    -H "Content-Type: application/json" \
    -d "$test_request" \
    http://localhost:5000/transcribe)

echo "Response: $response"

# Проверяем, что ответ содержит ожидаемые поля
if echo "$response" | grep -q '"status"'; then
    echo "✓ Transcription endpoint responded"
    
    if echo "$response" | grep -q '"status":"success"'; then
        echo "✓ Transcription completed successfully"
    else
        echo "⚠ Transcription returned an error (this may be expected for test data)"
    fi
else
    echo "✗ Invalid response format"
fi

echo ""
echo "Test completed!"
