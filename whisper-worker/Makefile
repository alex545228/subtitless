# Makefile для whisper service

.PHONY: all clean install build

# Настройки компилятора
CXX = g++
CXXFLAGS = -std=c++17 -O2 -Wall -Wextra
LIBS = -lpthread

# Файлы и цели
SOURCE = simple_server.cpp
TARGET = whisper_service

all: build

info:
	@echo "Building whisper service..."
	@echo "Using simple HTTP server implementation"

build: info
	@echo "Compiling $(SOURCE)..."
	$(CXX) $(CXXFLAGS) -o $(TARGET) $(SOURCE) $(LIBS)
	@echo "Build complete: $(TARGET)"

clean:
	@echo "Cleaning build files..."
	rm -f $(TARGET)

install:
	@echo "No additional installation required"

# Запуск для тестирования
run: build
	./$(TARGET)

# Проверка зависимостей
check:
	@echo "Checking dependencies..."
	@which yt-dlp > /dev/null || echo "Warning: yt-dlp not found"
	@test -f "./whisper.cpp/build/bin/whisper-cli" || echo "Warning: whisper-cli not built"
	@test -f "./whisper.cpp/models/ggml-base.bin" || echo "Warning: whisper model not found"
