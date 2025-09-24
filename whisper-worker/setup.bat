@echo off
echo Installing dependencies for Whisper.cpp service on Windows...
echo.

REM Проверяем наличие git
git --version >nul 2>&1
if %errorlevel% neq 0 (
    echo [ERROR] Git is not installed or not in PATH
    echo Please install Git from: https://git-scm.com/download/win
    echo.
    pause
    exit /b 1
)

REM Проверяем наличие компилятора
where gcc >nul 2>&1
if %errorlevel% neq 0 (
    echo [ERROR] GCC compiler not found
    echo Please install MinGW-w64 or use Visual Studio Developer Command Prompt
    echo MinGW-w64: https://www.mingw-w64.org/downloads/
    echo.
    pause
    exit /b 1
)

REM Проверяем наличие make
where make >nul 2>&1
if %errorlevel% neq 0 (
    echo [ERROR] Make utility not found
    echo Please install make utility (usually comes with MinGW-w64)
    echo.
    pause
    exit /b 1
)

REM Проверяем наличие ffmpeg
where ffmpeg >nul 2>&1
if %errorlevel% neq 0 (
    echo [WARNING] FFmpeg not found in PATH
    echo Please install FFmpeg from: https://ffmpeg.org/download.html
    echo You can also download from: https://github.com/BtbN/FFmpeg-Builds/releases
    echo.
)

REM Проверяем наличие Python и pip
python --version >nul 2>&1
if %errorlevel% neq 0 (
    echo [WARNING] Python not found
    echo Some features may require Python for yt-dlp
    echo Install from: https://www.python.org/downloads/
    echo.
) else (
    echo [INFO] Installing yt-dlp...
    pip install yt-dlp
)

echo.
echo [INFO] Cloning and building whisper.cpp...
if not exist "whisper.cpp" (
    git clone https://github.com/ggerganov/whisper.cpp.git
)

cd whisper.cpp
make clean
make

if %errorlevel% neq 0 (
    echo [ERROR] Failed to build whisper.cpp
    echo Please check the build logs above
    pause
    exit /b 1
)

echo.
echo [INFO] Downloading whisper models...
cd models
if not exist "ggml-large.bin" (
    echo Downloading large model...
    bash ./download-ggml-model.sh large
    if %errorlevel% neq 0 (
        echo [WARNING] Failed to download large model, trying with curl...
        curl -L -o ggml-large.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large.bin
    )
)

cd ..
cd ..

echo.
echo [INFO] Creating temp directory...
if not exist "temp" mkdir temp

echo.
echo [SUCCESS] Setup completed!
echo.
echo To build the whisper service:
echo   make
echo.
echo To run the whisper service:
echo   make run
echo.
echo To test the service:
echo   make test
echo.
pause
