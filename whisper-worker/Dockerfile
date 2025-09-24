# Whisper Worker с готовыми бинарями (оптимизированная версия)
FROM ubuntu:22.04

# Неинтерактивный режим для apt и настройка timezone
ENV DEBIAN_FRONTEND=noninteractive
ENV TZ=UTC

# Устанавливаем только runtime зависимости (НЕ СОБИРАЕМ!)
RUN apt-get update && apt-get install -y \
    wget \
    gnupg \
    libevent-dev \
    libssl-dev \
    nlohmann-json3-dev \
    libgomp1 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Устанавливаем CUDA runtime (только runtime, НЕ SDK!)
RUN wget https://developer.download.nvidia.com/compute/cuda/repos/ubuntu2204/x86_64/cuda-keyring_1.0-1_all.deb \
    && dpkg -i cuda-keyring_1.0-1_all.deb \
    && apt-get update \
    && apt-get install -y \
        cuda-cudart-12-0 \
        libcublas-12-0 \
    && rm -rf /var/lib/apt/lists/* cuda-keyring_1.0-1_all.deb

WORKDIR /app

# Устанавливаем AMQP-CPP для RabbitMQ (минимальная сборка)
RUN apt-get update && apt-get install -y build-essential cmake git && \
    git clone https://github.com/CopernicaMarketingSoftware/AMQP-CPP.git && \
    cd AMQP-CPP && \
    mkdir build && cd build && \
    cmake .. -DAMQP-CPP_BUILD_SHARED=ON -DAMQP-CPP_LINUX_TCP=ON && \
    make -j$(nproc) && make install && ldconfig && \
    cd / && rm -rf AMQP-CPP && \
    apt-get remove -y build-essential cmake git && \
    apt-get autoremove -y && \
    rm -rf /var/lib/apt/lists/*

# КОПИРУЕМ ГОТОВЫЕ WHISPER БИНАРИ (вместо сборки!)
COPY whisper-build/bin/whisper-cli ./whisper-cli
COPY whisper-build/lib/libwhisper.so* ./
COPY whisper-build/lib/libggml*.so ./

# Загружаем модель whisper
RUN mkdir -p models && \
    wget -O models/ggml-medium.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin

# Копируем исходники whisper_worker
COPY whisper_worker.cpp .
COPY Makefile_worker .
COPY include/ ./include/

# Создаем temp директорию
RUN mkdir -p temp

# Собираем ТОЛЬКО whisper_worker (whisper.cpp уже готов!)
RUN apt-get update && apt-get install -y build-essential && \
    make -f Makefile_worker clean && make -f Makefile_worker && \
    apt-get remove -y build-essential && \
    apt-get autoremove -y && \
    rm -rf /var/lib/apt/lists/*

# Устанавливаем права доступа на исполняемые файлы и обновляем линковщик
RUN chmod +x whisper-cli whisper_worker && ldconfig

# Проверяем что все на месте
RUN ls -la whisper-cli whisper_worker libwhisper.so* libggml*.so

# КРИТИЧНО: Настройка переменных окружения для CUDA
ENV CUDA_HOME=/usr/local/cuda-12.0
ENV LD_LIBRARY_PATH="/app:/usr/local/cuda-12.0/lib64:/usr/local/cuda/lib64:${LD_LIBRARY_PATH}"
ENV PATH="/usr/local/cuda-12.0/bin:/usr/local/cuda/bin:${PATH}"
ENV NVIDIA_VISIBLE_DEVICES=all
ENV NVIDIA_DRIVER_CAPABILITIES=compute,utility

# Настройка подключения к RabbitMQ (обновленная для subtitless)
ENV RABBITMQ_URL="amqp://subtitless:subtitless123@rabbitmq:5672/subtitless"

# Делаем исполняемые файлы исполняемыми
RUN chmod +x whisper-cli whisper_worker && ldconfig

# Очистка сборочных зависимостей для уменьшения размера (только те что еще есть)
RUN apt-get autoremove -y && \
    rm -rf /var/lib/apt/lists/*

# Запуск whisper worker
CMD ["./whisper_worker"]