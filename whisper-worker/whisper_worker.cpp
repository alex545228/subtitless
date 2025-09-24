#include <iostream>
#include <string>
#include <vector>
#include <fstream>
#include <sstream>
#include <cstdlib>
#include <filesystem>
#include <chrono>
#include <thread>
#include <atomic>
#include <regex>
#include <cstdio>
#include <memory>
#include <stdexcept>
#include <map>
#include <ctime>
#include <iomanip>

// RabbitMQ библиотека
#include <amqpcpp.h>
#include <amqpcpp/libevent.h>
#include <event2/event.h>

// JSON библиотека
#include <nlohmann/json.hpp>

using json = nlohmann::json;
namespace fs = std::filesystem;

class WhisperRabbitMQWorker {
private:
    std::string whisper_executable = "./whisper-cli";
    std::string model_path = "./models/ggml-medium.bin";  // Используем medium для экономии памяти
    std::string temp_dir = "/tmp/whisper";
    bool gpu_enabled = true;  // Включаем GPU по умолчанию
    
    // RabbitMQ connection settings (обновлено для subtitless)
    std::string rabbitmq_url = "amqp://subtitless:subtitless123@rabbitmq:5672/subtitless";
    
    // libevent
    struct event_base* event_loop;
    AMQP::LibEventHandler* handler;
    AMQP::TcpConnection* connection;
    AMQP::TcpChannel* channel;
    
    // Connection status tracking
    bool connection_lost = false;

public:
    WhisperRabbitMQWorker() {
        // Создаем директорию для временных файлов
        if (!fs::exists(temp_dir)) {
            fs::create_directories(temp_dir);
        }
        
        // Проверяем доступность GPU
        check_gpu_availability();
        
        // Получаем URL из переменной среды
        if (const char* env_url = std::getenv("RABBITMQ_URL")) {
            rabbitmq_url = env_url;
        }
        
        // Инициализируем libevent
        event_loop = event_base_new();
        handler = new AMQP::LibEventHandler(event_loop);
        
        connection = nullptr;
        channel = nullptr;
    }
    
    ~WhisperRabbitMQWorker() {
        std::cout << "🔄 Закрытие WhisperRabbitMQWorker..." << std::endl;
        
        // Безопасно закрываем канал
        if (channel) {
            try {
                if (channel->usable()) {
                    channel->close();
                }
            } catch (const std::exception& e) {
                std::cerr << "⚠️ Ошибка закрытия канала: " << e.what() << std::endl;
            }
            delete channel;
            channel = nullptr;
        }
        
        // Закрываем соединение
        if (connection) {
            try {
                if (connection->usable()) {
                    connection->close();
                }
            } catch (const std::exception& e) {
                std::cerr << "⚠️ Ошибка закрытия соединения: " << e.what() << std::endl;
            }
            delete connection;
            connection = nullptr;
        }
        
        if (handler) {
            delete handler;
            handler = nullptr;
        }
        
        if (event_loop) {
            event_base_free(event_loop);
            event_loop = nullptr;
        }
        
        std::cout << "✅ WhisperRabbitMQWorker закрыт" << std::endl;
    }

    void check_gpu_availability() {
        try {
            // Проверяем доступность CUDA и получаем информацию о GPU
            std::string gpu_info = exec_command("nvidia-smi --query-gpu=name,memory.total,compute_cap --format=csv,noheader,nounits 2>/dev/null || echo 'no_gpu'");
            
            if (gpu_info.find("no_gpu") == std::string::npos && !gpu_info.empty()) {
                std::cout << "🚀 Обнаружены GPU:" << std::endl;
                
                // Парсим информацию о GPU
                std::istringstream gpu_stream(gpu_info);
                std::string line;
                int gpu_count = 0;
                
                while (std::getline(gpu_stream, line) && !line.empty()) {
                    std::cout << "   GPU " << gpu_count << ": " << line << std::endl;
                    
                    // Проверяем compute capability для RTX 3050 и других карт
                    if (line.find("RTX 3050") != std::string::npos || 
                        line.find("RTX 30") != std::string::npos ||
                        line.find("RTX 40") != std::string::npos ||
                        line.find("GTX 16") != std::string::npos ||
                        line.find("RTX 20") != std::string::npos ||
                        line.find("Quadro") != std::string::npos ||
                        line.find("Tesla") != std::string::npos) {
                        std::cout << "   ✅ Поддерживаемая архитектура обнаружена" << std::endl;
                    }
                    gpu_count++;
                }
                
                // Проверяем доступность CUDA runtime
                std::string cuda_version = exec_command("nvcc --version 2>/dev/null | grep 'release' || nvidia-smi | grep 'CUDA Version' || echo 'no_cuda_runtime'");
                if (cuda_version.find("no_cuda_runtime") == std::string::npos) {
                    std::cout << "✅ CUDA Runtime: " << cuda_version.substr(0, 100) << "..." << std::endl;
                } else {
                    std::cout << "⚠️ CUDA Runtime не найден, но драйвер доступен" << std::endl;
                }
                
                // Проверяем что whisper.cpp собран с CUDA
                std::string whisper_check = exec_command(whisper_executable + " --help 2>&1 | grep -i 'gpu\\|cuda' || echo 'no_gpu_support'");
                if (whisper_check.find("no_gpu_support") == std::string::npos && !whisper_check.empty()) {
                    std::cout << "✅ Whisper.cpp собран с GPU поддержкой" << std::endl;
                    std::cout << "   GPU параметры: " << whisper_check.substr(0, 200) << "..." << std::endl;
                    gpu_enabled = true;
                } else {
                    std::cout << "⚠️ Whisper.cpp собран без GPU поддержки, используем CPU" << std::endl;
                    gpu_enabled = false;
                }
                
                // Проверяем свободную память GPU
                std::string memory_info = exec_command("nvidia-smi --query-gpu=memory.free --format=csv,noheader,nounits 2>/dev/null");
                if (!memory_info.empty()) {
                    std::cout << "💾 Свободная память GPU: " << memory_info << " MB" << std::endl;
                }
                
            } else {
                std::cout << "⚠️ NVIDIA GPU не обнаружен, используем CPU" << std::endl;
                gpu_enabled = false;
            }
            
            // Дополнительная информация о системе
            std::string cpu_info = exec_command("nproc 2>/dev/null || echo '4'");
            std::cout << "🖥️ CPU ядер доступно: " << cpu_info << std::endl;
            
        } catch (const std::exception& e) {
            std::cout << "⚠️ Ошибка проверки GPU: " << e.what() << ", используем CPU" << std::endl;
            gpu_enabled = false;
        }
        
        std::cout << "🔧 Режим обработки: " << (gpu_enabled ? "GPU" : "CPU") << std::endl;
    }

    bool connect_to_rabbitmq() {
        try {
            std::cout << "🐰 Подключение к микросервисному RabbitMQ: " << rabbitmq_url << std::endl;
            
            // Подключение к микросервисному RabbitMQ
            AMQP::Address addr(rabbitmq_url);
            connection = new AMQP::TcpConnection(handler, addr);
            channel = new AMQP::TcpChannel(connection);
            
            // Объявляем очереди для subtitless
            AMQP::Table queue_args;
            queue_args["x-message-ttl"] = 3600000;  // 1 час
            queue_args["x-max-length"] = 10000;
            
            // Whisper worker слушает whisper_tasks и отправляет в whisper_results
            channel->declareQueue("whisper_tasks", AMQP::durable, queue_args);
            channel->declareQueue("whisper_results", AMQP::durable, queue_args);
            
            std::cout << "✅ Подключение к микросервисному RabbitMQ установлено" << std::endl;
            return true;
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка подключения к RabbitMQ: " << e.what() << std::endl;
            return false;
        }
    }

    void start_consuming() {
        try {
            std::cout << "🚀 Whisper Worker готов к обработке задач" << std::endl;
            
            // Создаем потребителя
            auto startCb = [this](const std::string& consumertag) {
                std::cout << "👂 Слушаем очередь whisper_tasks (consumer: " << consumertag << ")" << std::endl;
            };
            
            auto messageCb = [this](const AMQP::Message& message, uint64_t deliveryTag, bool redelivered) {
                this->handle_message(message, deliveryTag, redelivered);
            };
            
            channel->consume("whisper_tasks")
                   .onReceived(messageCb)
                   .onSuccess(startCb);
            
            // Запускаем event loop
            event_base_dispatch(event_loop);
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка в start_consuming: " << e.what() << std::endl;
        }
    }

    void handle_message(const AMQP::Message& message, uint64_t deliveryTag, bool /*redelivered*/) {
        try {
            std::string message_body(message.body(), message.bodySize());
            std::cout << "📨 Получено сообщение: " << message_body << std::endl;
            
            json task_data = json::parse(message_body);
            
            std::string job_id = task_data["job_id"].get<std::string>();
            std::string composite_id = task_data["composite_id"].get<std::string>();
            
            // Логируем содержимое JSON для отладки
            std::cout << "🔍 Отладка: JSON содержимое: " << task_data.dump() << std::endl;
            
            // Получаем путь к аудио файлу - может быть в audio_file или file_path
            std::string audio_file;
            if (task_data.contains("audio_file")) {
                audio_file = task_data["audio_file"].get<std::string>();
                std::cout << "✅ Найден audio_file: " << audio_file << std::endl;
            } else if (task_data.contains("file_path")) {
                audio_file = task_data["file_path"].get<std::string>();
                std::cout << "✅ Найден file_path: " << audio_file << std::endl;
            } else {
                std::cout << "❌ Не найден ни audio_file, ни file_path" << std::endl;
                throw std::runtime_error("Не найден путь к аудио файлу (audio_file или file_path)");
            }
            
            std::string language = task_data.value("language", std::string("auto"));
            
            // Обрабатываем аудио
            json result = transcribe_audio_file(audio_file, language);
            
            if (result.contains("status") && std::string(result["status"]) == "success") {
                // Подготавливаем результат для отправки
                json final_result = {
                    {"job_id", job_id},
                    {"composite_id", composite_id},
                    {"service", "whisper"},
                    {"status", "completed"},
                    {"result_type", "transcription"},
                    {"transcription", result},
                    {"processing_time_ms", result.value("processing_time_ms", 0)},
                    {"timestamp", get_iso_timestamp()}
                };
                
                // Отправляем результат в JSON merger
                send_result_to_merger(final_result);
                
                std::cout << "✅ Whisper задача " << job_id << " завершена успешно" << std::endl;
                
            } else {
                // Готовим ошибочный результат
                json error_result = {
                    {"job_id", job_id},
                    {"composite_id", composite_id},
                    {"service", "whisper"},
                    {"status", "error"},
                    {"result_type", "transcription"},
                    {"error", result.value("error", "Unknown transcription error")},
                    {"timestamp", get_iso_timestamp()}
                };
                
                send_result_to_merger(error_result);
                std::cerr << "❌ Ошибка транскрипции " << job_id << ": " << result.value("error", "Unknown error") << std::endl;
            }
            
            // Подтверждаем обработку с проверкой канала
            if (channel && channel->usable()) {
                channel->ack(deliveryTag);
                std::cout << "✅ Сообщение подтверждено" << std::endl;
            } else {
                std::cerr << "⚠️ Канал недоступен для подтверждения" << std::endl;
            }
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка обработки сообщения: " << e.what() << std::endl;
            
            // Безопасный reject с проверкой канала
            if (channel && channel->usable()) {
                try {
                    channel->reject(deliveryTag, true); // Requeue message
                    std::cout << "🔄 Сообщение отклонено и возвращено в очередь" << std::endl;
                } catch (const std::exception& reject_e) {
                    std::cerr << "❌ Ошибка отклонения сообщения: " << reject_e.what() << std::endl;
                }
            } else {
                std::cerr << "⚠️ Канал недоступен для отклонения" << std::endl;
            }
        }
    }

    bool ensure_connection() {
        // Проверяем статус соединения с микросервисным RabbitMQ
        if (!connection || !connection->usable() || connection_lost) {
            std::cout << "⚠️ Соединение с микросервисным RabbitMQ потеряно, переподключаемся..." << std::endl;
            
            // Очистка старого соединения
            if (channel) {
                delete channel;
                channel = nullptr;
            }
            if (connection) {
                delete connection;
                connection = nullptr;
            }
            
            // Переподключение
            try {
                AMQP::Address addr(rabbitmq_url);
                connection = new AMQP::TcpConnection(handler, addr);
                channel = new AMQP::TcpChannel(connection);
                connection_lost = false;
                
                // Переобъявляем очереди
                AMQP::Table queue_args;
                queue_args["x-message-ttl"] = 3600000;
                queue_args["x-max-length"] = 10000;
                channel->declareQueue("whisper_results", AMQP::durable, queue_args);
                
                std::cout << "✅ Переподключение к микросервисному RabbitMQ выполнено" << std::endl;
                return true;
            } catch (const std::exception& e) {
                std::cerr << "❌ Ошибка переподключения: " << e.what() << std::endl;
                return false;
            }
        }
        
        return true;
    }

    void send_result_to_merger(const json& result_data) {
        // Проверяем и обеспечиваем подключение перед отправкой
        if (!ensure_connection()) {
            std::cerr << "❌ Не удалось восстановить соединение с RabbitMQ" << std::endl;
            return;
        }
        
        try {
            std::string result_body = result_data.dump();
            
            channel->publish("", "whisper_results", result_body);
            
            std::cout << "📤 Результат отправлен в whisper_results" << std::endl;
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка отправки результата: " << e.what() << std::endl;
            
            // Попытка переподключения и повторной отправки
            std::cout << "🔄 Попытка переподключения и повторной отправки..." << std::endl;
            if (ensure_connection()) {
                try {
                    std::string result_body = result_data.dump();
                    channel->publish("", "whisper_results", result_body);
                    std::cout << "✅ Результат отправлен после переподключения" << std::endl;
                } catch (const std::exception& retry_e) {
                    std::cerr << "❌ Повторная отправка не удалась: " << retry_e.what() << std::endl;
                }
            }
        }
    }

    // Выполнение команды и получение результата
    std::string exec_command(const std::string& cmd) {
        std::array<char, 128> buffer;
        std::string result;
        std::unique_ptr<FILE, decltype(&pclose)> pipe(popen(cmd.c_str(), "r"), pclose);
        
        if (!pipe) {
            throw std::runtime_error("popen() failed!");
        }
        
        while (fgets(buffer.data(), buffer.size(), pipe.get()) != nullptr) {
            result += buffer.data();
        }
        
        return result;
    }

    // Транскрипция аудио файла с оптимизированной GPU поддержкой
    json transcribe_audio_file(const std::string& audio_path, const std::string& language = "auto") {
        try {
            std::string temp_output = temp_dir + "/whisper_output_" + std::to_string(std::time(nullptr));
            std::string cmd = whisper_executable + " -m \"" + model_path + "\" -f \"" + audio_path + "\"";
            
            // Добавляем опции для whisper-cli
            cmd += " -oj"; // JSON output
            cmd += " -of \"" + temp_output + "\""; // Output file prefix
            
            // Определяем язык
            if (language == "auto") {
                // Не указываем язык, пусть whisper определит автоматически
            } else {
                cmd += " -l " + language; // Language
            }
            
            cmd += " -t 4"; // 4 threads
            cmd += " -p 1"; // Print progress
            cmd += " -pc"; // Print colors
            
            // GPU и FP16 опции для экономии памяти на RTX 3050
            if (gpu_enabled) {
                // Проверим, поддерживает ли whisper CUDA
                std::string whisper_help = exec_command(whisper_executable + " --help 2>&1");
                
                // Добавляем GPU флаги если они поддерживаются
                if (whisper_help.find("cuda") != std::string::npos || whisper_help.find("gpu") != std::string::npos) {
                    // Whisper.cpp современные версии поддерживают:
                    if (whisper_help.find("--gpu") != std::string::npos) {
                        cmd += " --gpu"; // Включаем GPU
                    }
                    if (whisper_help.find("--flash-attn") != std::string::npos) {
                        cmd += " --flash-attn"; // Flash Attention для ускорения
                    }
                    std::cout << "🚀 Используем GPU с CUDA поддержкой (оптимизировано для RTX 3050)" << std::endl;
                    std::cout << "💡 Доступные GPU опции в whisper: " << std::endl;
                    std::cout << "   " << whisper_help.substr(whisper_help.find("gpu"), 200) << "..." << std::endl;
                } else {
                    std::cout << "⚠️ Whisper скомпилирован без CUDA поддержки" << std::endl;
                    std::cout << "📖 Доступные опции whisper:" << std::endl;
                    std::cout << "   " << whisper_help.substr(0, 300) << "..." << std::endl;
                    gpu_enabled = false; // Отключаем GPU флаг для дальнейшего использования
                }
            } else {
                cmd += " --no-gpu"; // Явно отключаем GPU если он недоступен
                std::cout << "🖥️ Используем CPU обработку" << std::endl;
            }
            
            std::cout << "🎤 Запуск whisper-cli" << (gpu_enabled ? " (GPU)" : " (CPU)") << std::endl;
            std::cout << "📋 Команда: " << cmd.substr(0, 150) << "..." << std::endl;
            
            auto start_time = std::chrono::high_resolution_clock::now();
            
            // Мониторинг GPU использования перед запуском
            std::string gpu_usage_before = "";
            std::string gpu_memory_before = "";
            if (gpu_enabled) {
                try {
                    gpu_usage_before = exec_command("nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits 2>/dev/null | head -1");
                    gpu_memory_before = exec_command("nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits 2>/dev/null | head -1");
                    std::cout << "🔍 GPU состояние до обработки: " << gpu_usage_before.substr(0, 10) << "% использование, " 
                              << gpu_memory_before.substr(0, 10) << "MB памяти" << std::endl;
                } catch (...) {
                    std::cout << "⚠️ Не удалось получить статистику GPU" << std::endl;
                }
            }
            
            // Запускаем whisper
            int whisper_result = std::system(cmd.c_str());
            
            auto end_time = std::chrono::high_resolution_clock::now();
            auto elapsed = std::chrono::duration_cast<std::chrono::seconds>(end_time - start_time);
            
            // Мониторинг GPU использования после обработки
            std::string gpu_usage_after = "";
            std::string gpu_memory_after = "";
            bool gpu_actually_used = false;
            
            if (gpu_enabled) {
                try {
                    gpu_usage_after = exec_command("nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits 2>/dev/null | head -1");
                    gpu_memory_after = exec_command("nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits 2>/dev/null | head -1");
                    
                    // Проверяем, изменилось ли использование памяти (индикатор GPU активности)
                    int memory_before = 0, memory_after = 0;
                    try {
                        memory_before = std::stoi(gpu_memory_before.substr(0, gpu_memory_before.find_first_not_of("0123456789")));
                        memory_after = std::stoi(gpu_memory_after.substr(0, gpu_memory_after.find_first_not_of("0123456789")));
                        
                        if (memory_after > memory_before + 100) { // Если использование памяти увеличилось более чем на 100MB
                            gpu_actually_used = true;
                            std::cout << "✅ GPU реально использовался: память увеличилась с " 
                                      << memory_before << "MB до " << memory_after << "MB" << std::endl;
                        } else {
                            std::cout << "⚠️ Возможно, GPU не использовался: изменение памяти " 
                                      << memory_before << "MB -> " << memory_after << "MB" << std::endl;
                        }
                    } catch (...) {
                        std::cout << "🔍 GPU состояние после обработки: " << gpu_usage_after.substr(0, 10) 
                                  << "% использование, " << gpu_memory_after.substr(0, 10) << "MB памяти" << std::endl;
                    }
                    
                    // Дополнительная проверка - ищем процессы CUDA
                    std::string cuda_processes = exec_command("nvidia-smi --query-compute-apps=pid,name,used_memory --format=csv,noheader 2>/dev/null || echo 'no_processes'");
                    if (cuda_processes.find("whisper") != std::string::npos || cuda_processes.find("main") != std::string::npos) {
                        gpu_actually_used = true;
                        std::cout << "✅ Обнаружены CUDA процессы Whisper: " << cuda_processes.substr(0, 100) << "..." << std::endl;
                    }
                    
                } catch (const std::exception& e) {
                    std::cout << "⚠️ Ошибка мониторинга GPU: " << e.what() << std::endl;
                }
            }
            
            if (whisper_result != 0) {
                std::cerr << "❌ Whisper завершился с ошибкой: " << whisper_result << std::endl;
                return json{{"status", "error"}, {"error", "Whisper processing failed"}, {"exit_code", whisper_result}};
            }
            
            std::cout << "✅ Whisper обработка завершена за " << elapsed.count() << " секунд" << std::endl;
            
            // Читаем результат из JSON файла (whisper-cli создает .json файл)
            std::string json_output = temp_output + ".json";
            
            // Проверяем существование выходного файла
            if (!fs::exists(json_output)) {
                std::cerr << "❌ JSON файл не найден: " << json_output << std::endl;
                
                // Пробуем найти другие возможные выходные файлы
                std::vector<std::string> possible_files = {
                    temp_output + ".txt",
                    temp_output + ".vtt", 
                    temp_output + ".srt",
                    temp_output,
                    temp_output + "_output.json"
                };
                
                bool found = false;
                for (const auto& file : possible_files) {
                    if (fs::exists(file)) {
                        std::cout << "📄 Найден альтернативный файл: " << file << std::endl;
                        
                        // Если это текстовый файл, читаем его и создаем JSON
                        if (file.length() > 4 && (
                            file.substr(file.length() - 4) == ".txt" || 
                            file.substr(file.length() - 4) == ".srt" || 
                            file.substr(file.length() - 4) == ".vtt")) {
                            std::ifstream alt_file(file);
                            std::string text_content((std::istreambuf_iterator<char>(alt_file)),
                                                   std::istreambuf_iterator<char>());
                            alt_file.close();
                            
                            // Создаем простой JSON с текстом
                            json simple_result;
                            simple_result["status"] = "success";
                            simple_result["text"] = text_content;
                            simple_result["processing_time_ms"] = elapsed.count() * 1000;
                            simple_result["gpu_used"] = gpu_enabled;
                            simple_result["processing_device"] = gpu_enabled ? "NVIDIA GPU" : "CPU";
                            simple_result["note"] = "Parsed from " + file;
                            
                            std::cout << "✅ Создан результат из текстового файла" << std::endl;
                            
                            // Удаляем временные файлы
                            for (const auto& cleanup_file : possible_files) {
                                if (fs::exists(cleanup_file)) {
                                    std::remove(cleanup_file.c_str());
                                }
                            }
                            
                            return simple_result;
                        }
                        found = true;
                        break;
                    }
                }
                
                if (!found) {
                    // Выводим содержимое временной директории для отладки
                    std::cout << "📁 Содержимое " << temp_dir << ":" << std::endl;
                    for (const auto& entry : fs::directory_iterator(temp_dir)) {
                        std::cout << "   - " << entry.path().filename() << std::endl;
                    }
                    
                    return json{{"status", "error"}, {"error", "No output files found"}};
                }
            }
            
            std::ifstream result_file(json_output);
            if (!result_file.is_open()) {
                std::cerr << "❌ Не удалось открыть выходной файл: " << json_output << std::endl;
                return json{{"status", "error"}, {"error", "Failed to read output file"}};
            }
            
            std::string result_content((std::istreambuf_iterator<char>(result_file)),
                                      std::istreambuf_iterator<char>());
            result_file.close();
            
            // Удаляем временные файлы
            std::remove(json_output.c_str());
            std::remove((temp_output + ".txt").c_str());
            std::remove((temp_output + ".vtt").c_str());
            std::remove((temp_output + ".srt").c_str());
            
            if (result_content.empty()) {
                std::cerr << "❌ Пустой результат от whisper" << std::endl;
                return json{{"status", "error"}, {"error", "Empty result from whisper"}};
            }
            
            // Парсим JSON результат
            json result = json::parse(result_content);
            
            // Добавляем метаданные и статус успеха
            result["status"] = "success";
            result["processing_time_ms"] = elapsed.count() * 1000;
            result["gpu_requested"] = gpu_enabled;
            result["gpu_actually_used"] = gpu_actually_used;
            result["processing_device"] = gpu_actually_used ? "NVIDIA GPU" : "CPU";
            result["device_optimization"] = gpu_actually_used ? "RTX 3050 optimized with CUDA" : "Multi-core CPU";
            
            if (gpu_actually_used) {
                result["gpu_memory_optimization"] = "CUDA acceleration";
                result["model_size"] = "medium (GPU optimized)";
                result["gpu_usage_before"] = gpu_usage_before;
                result["gpu_usage_after"] = gpu_usage_after;
                result["gpu_memory_before"] = gpu_memory_before;
                result["gpu_memory_after"] = gpu_memory_after;
            } else if (gpu_enabled) {
                result["gpu_fallback_reason"] = "GPU was requested but may not have been used";
                result["model_size"] = "medium (intended for GPU)";
            }
            
            // Проверяем что есть transcription
            if (result.contains("transcription") && result["transcription"].is_array()) {
                std::cout << "🎯 Транскрипция успешна: " << result["transcription"].size() << " сегментов" << std::endl;
            }
            
            return result;
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка транскрипции: " << e.what() << std::endl;
            return json{{"status", "error"}, {"error", e.what()}};
        }
    }

    // Парсинг вывода whisper
    json parse_whisper_output(const std::string& output_file, long processing_time_ms) {
        try {
            if (!fs::exists(output_file)) {
                return {
                    {std::string("status"), std::string("error")},
                    {std::string("message"), std::string("Whisper output file not found")}
                };
            }

            std::ifstream file(output_file);
            std::string content((std::istreambuf_iterator<char>(file)),
                              std::istreambuf_iterator<char>());
            file.close();
            
            // Очищаем невалидные UTF-8 символы более тщательно
            std::string clean_content;
            clean_content.reserve(content.size());
            
            for (size_t i = 0; i < content.size(); ++i) {
                unsigned char c = static_cast<unsigned char>(content[i]);
                
                // ASCII символы (0-127) - валидные
                if (c < 128) {
                    clean_content += c;
                    continue;
                }
                
                // Проверяем многобайтовые UTF-8 последовательности
                size_t utf8_len = 0;
                if ((c & 0xE0) == 0xC0) utf8_len = 2;        // 110xxxxx - 2 байта
                else if ((c & 0xF0) == 0xE0) utf8_len = 3;   // 1110xxxx - 3 байта  
                else if ((c & 0xF8) == 0xF0) utf8_len = 4;   // 11110xxx - 4 байта
                
                // Проверяем валидность многобайтовой последовательности
                bool valid_utf8 = false;
                if (utf8_len > 0 && i + utf8_len <= content.size()) {
                    valid_utf8 = true;
                    for (size_t j = 1; j < utf8_len; ++j) {
                        unsigned char next = static_cast<unsigned char>(content[i + j]);
                        if ((next & 0xC0) != 0x80) { // Продолжающие байты должны быть 10xxxxxx
                            valid_utf8 = false;
                            break;
                        }
                    }
                }
                
                if (valid_utf8) {
                    // Добавляем валидную UTF-8 последовательность
                    for (size_t j = 0; j < utf8_len; ++j) {
                        clean_content += content[i + j];
                    }
                    i += utf8_len - 1; // Пропускаем обработанные байты
                } else {
                    // Заменяем невалидные байты пробелом
                    clean_content += ' ';
                }
            }
            
            json whisper_json;
            try {
                whisper_json = json::parse(clean_content);
            } catch (const json::parse_error& e) {
                return {
                    {std::string("status"), std::string("error")},
                    {std::string("message"), std::string("Error parsing whisper output: ") + e.what()}
                };
            }
            
            json segments = json::array();
            std::string full_text = "";
            
            // Парсим JSON результат от whisper.cpp
            if (whisper_json.contains("transcription") && whisper_json["transcription"].is_array()) {
                for (const auto& segment : whisper_json["transcription"]) {
                    if (segment.contains("timestamps") && segment.contains("text")) {
                        const auto& timestamps = segment["timestamps"];
                        std::string text = segment["text"];
                        
                        if (timestamps.contains("from") && timestamps.contains("to")) {
                            // Конвертируем временные метки (могут быть строками или числами)
                            double start_time = 0.0, end_time = 0.0;
                            
                            if (timestamps["from"].is_string()) {
                                start_time = std::stod(timestamps["from"].get<std::string>()) / 1000.0;
                            } else if (timestamps["from"].is_number()) {
                                start_time = timestamps["from"].get<double>() / 1000.0;
                            }
                            
                            if (timestamps["to"].is_string()) {
                                end_time = std::stod(timestamps["to"].get<std::string>()) / 1000.0;
                            } else if (timestamps["to"].is_number()) {
                                end_time = timestamps["to"].get<double>() / 1000.0;
                            }
                            
                            json parsed_segment = {
                                {std::string("start"), start_time},
                                {std::string("end"), end_time},
                                {std::string("text"), text}
                            };
                            
                            segments.push_back(parsed_segment);
                            full_text += text + " ";
                        }
                    }
                }
            }
            
            // Генерируем VTT
            std::string vtt_content = generate_vtt(segments);
            
            // Очищаем временный файл
            fs::remove(output_file);
            
            return {
                {std::string("status"), std::string("success")},
                {std::string("segments"), segments},
                {std::string("full_text"), full_text},
                {std::string("vtt"), vtt_content},
                {std::string("processing_time_ms"), processing_time_ms},
                {std::string("language"), std::string("detected")} // whisper.cpp не всегда возвращает язык
            };
            
        } catch (const std::exception& e) {
            return {
                {std::string("status"), std::string("error")},
                {std::string("message"), std::string("Error parsing whisper output: ") + e.what()}
            };
        }
    }

    // Генерация VTT формата
    std::string generate_vtt(const json& segments) {
        std::ostringstream vtt;
        vtt << "WEBVTT\n\n";
        
        for (const auto& segment : segments) {
            double start = segment[std::string("start")];
            double end = segment[std::string("end")];
            std::string text = segment[std::string("text")];
            
            vtt << format_timestamp(start) << " --> " << format_timestamp(end) << "\n";
            vtt << text << "\n\n";
        }
        
        return vtt.str();
    }

    // Форматирование временной метки
    std::string format_timestamp(double seconds) {
        int hours = static_cast<int>(seconds / 3600);
        int minutes = static_cast<int>((seconds - hours * 3600) / 60);
        double secs = seconds - hours * 3600 - minutes * 60;
        
        char buffer[20];
        std::sprintf(buffer, "%02d:%02d:%06.3f", hours, minutes, secs);
        return std::string(buffer);
    }

    std::string get_iso_timestamp() {
        auto now = std::chrono::system_clock::now();
        auto time_t = std::chrono::system_clock::to_time_t(now);
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
            now.time_since_epoch()) % 1000;
        
        std::ostringstream oss;
        oss << std::put_time(std::gmtime(&time_t), "%Y-%m-%dT%H:%M:%S");
        oss << '.' << std::setfill('0') << std::setw(3) << ms.count() << 'Z';
        return oss.str();
    }
};

int main() {
    try {
        std::cout << "🎤 NeuroClip Whisper RabbitMQ Worker запущен" << std::endl;
        
        WhisperRabbitMQWorker worker;
        
        if (!worker.connect_to_rabbitmq()) {
            std::cerr << "❌ Не удалось подключиться к RabbitMQ" << std::endl;
            return 1;
        }
        
        worker.start_consuming();
        
    } catch (const std::exception& e) {
        std::cerr << "❌ Ошибка: " << e.what() << std::endl;
        return 1;
    }
    
    return 0;
}
