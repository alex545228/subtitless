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

class VideoOverlayService {
private:
    std::string temp_dir = "/app/temp";
    std::string output_dir = "/app/output";
    std::string fonts_dir = "/app/fonts";
    std::string uploads_dir = "/app/uploads";
    
    // RabbitMQ connection settings
    std::string rabbitmq_url = "amqp://subtitless:subtitless123@rabbitmq:5672/subtitless";
    
    // libevent
    struct event_base* event_loop;
    AMQP::LibEventHandler* handler;
    AMQP::TcpConnection* connection;
    AMQP::TcpChannel* channel;
    
    // Connection status tracking
    bool connection_lost = false;

public:
    VideoOverlayService() {
        // Создаем необходимые директории
        for (const auto& dir : {temp_dir, output_dir, fonts_dir, uploads_dir}) {
            if (!fs::exists(dir)) {
                fs::create_directories(dir);
            }
        }
        
        // Получаем URL из переменной среды
        if (const char* env_url = std::getenv("RABBITMQ_URL")) {
            rabbitmq_url = env_url;
        }
        
        // Проверяем доступность ffmpeg
        check_ffmpeg_availability();
        
        // Инициализируем libevent
        event_loop = event_base_new();
        handler = new AMQP::LibEventHandler(event_loop);
        
        connection = nullptr;
        channel = nullptr;
    }
    
    ~VideoOverlayService() {
        std::cout << "🔄 Закрытие VideoOverlayService..." << std::endl;
        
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
        
        std::cout << "✅ VideoOverlayService закрыт" << std::endl;
    }

    void check_ffmpeg_availability() {
        try {
            std::string ffmpeg_version = exec_command("ffmpeg -version 2>/dev/null | head -1 || echo 'not_found'");
            
            if (ffmpeg_version.find("not_found") == std::string::npos) {
                std::cout << "✅ FFmpeg найден: " << ffmpeg_version.substr(0, 50) << "..." << std::endl;
                
                // Проверяем доступные кодеки
                std::string codecs = exec_command("ffmpeg -codecs 2>/dev/null | grep -E 'h264|hevc|vp9|av1' | head -3 || echo 'no_codecs'");
                if (codecs.find("no_codecs") == std::string::npos) {
                    std::cout << "🎥 Доступные видео кодеки:" << std::endl;
                    std::istringstream codec_stream(codecs);
                    std::string line;
                    while (std::getline(codec_stream, line) && !line.empty()) {
                        std::cout << "   " << line.substr(0, 80) << "..." << std::endl;
                    }
                }
                
                // Проверяем фильтры для текста
                std::string text_filters = exec_command("ffmpeg -filters 2>/dev/null | grep -E 'drawtext|subtitles' || echo 'no_text_filters'");
                if (text_filters.find("no_text_filters") == std::string::npos) {
                    std::cout << "📝 Текстовые фильтры доступны" << std::endl;
                } else {
                    std::cout << "⚠️ Текстовые фильтры недоступны" << std::endl;
                }
                
            } else {
                std::cout << "❌ FFmpeg не найден!" << std::endl;
                throw std::runtime_error("FFmpeg не установлен или недоступен");
            }
        } catch (const std::exception& e) {
            std::cout << "❌ Ошибка проверки FFmpeg: " << e.what() << std::endl;
            throw;
        }
    }

    bool connect_to_rabbitmq() {
        try {
            std::cout << "🐰 Подключение к RabbitMQ: " << rabbitmq_url << std::endl;
            
            AMQP::Address addr(rabbitmq_url);
            connection = new AMQP::TcpConnection(handler, addr);
            channel = new AMQP::TcpChannel(connection);
            
            // Объявляем очереди
            AMQP::Table queue_args;
            queue_args["x-message-ttl"] = 3600000;  // 1 час
            queue_args["x-max-length"] = 10000;
            
            // Слушаем очередь для задач наложения субтитров
            channel->declareQueue("video_overlay_queue", AMQP::durable, queue_args);
            channel->declareQueue("video_overlay_results", AMQP::durable, queue_args);
            
            std::cout << "✅ Подключение к RabbitMQ установлено" << std::endl;
            return true;
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка подключения к RabbitMQ: " << e.what() << std::endl;
            return false;
        }
    }

    void start_consuming() {
        try {
            std::cout << "🚀 Video Overlay Service готов к обработке задач" << std::endl;
            
            auto startCb = [this](const std::string& consumertag) {
                std::cout << "👂 Слушаем очередь video_overlay_queue (consumer: " << consumertag << ")" << std::endl;
            };
            
            auto messageCb = [this](const AMQP::Message& message, uint64_t deliveryTag, bool redelivered) {
                this->handle_message(message, deliveryTag, redelivered);
            };
            
            channel->consume("video_overlay_queue")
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
            std::string video_file = task_data["video_file"].get<std::string>();
            
            // Получаем данные субтитров
            json subtitles_data = task_data["subtitles"];
            json subtitle_settings = task_data.value("subtitle_settings", json::object());
            
            // Обрабатываем видео с субтитрами
            json result = apply_subtitles_to_video(video_file, subtitles_data, subtitle_settings);
            
            if (result.contains("status") && std::string(result["status"]) == "success") {
                json final_result = {
                    {"job_id", job_id},
                    {"service", "video_overlay"},
                    {"status", "completed"},
                    {"result_type", "video_with_subtitles"},
                    {"output_file", result["output_file"]},
                    {"processing_time_ms", result.value("processing_time_ms", 0)},
                    {"timestamp", get_iso_timestamp()}
                };
                
                send_result(final_result);
                std::cout << "✅ Video overlay задача " << job_id << " завершена успешно" << std::endl;
                
            } else {
                json error_result = {
                    {"job_id", job_id},
                    {"service", "video_overlay"},
                    {"status", "error"},
                    {"error", result.value("error", "Unknown video processing error")},
                    {"timestamp", get_iso_timestamp()}
                };
                
                send_result(error_result);
                std::cerr << "❌ Ошибка обработки видео " << job_id << ": " << result.value("error", "Unknown error") << std::endl;
            }
            
            // Подтверждаем обработку
            if (channel && channel->usable()) {
                channel->ack(deliveryTag);
                std::cout << "✅ Сообщение подтверждено" << std::endl;
            }
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка обработки сообщения: " << e.what() << std::endl;
            
            if (channel && channel->usable()) {
                try {
                    channel->reject(deliveryTag, true);
                    std::cout << "🔄 Сообщение отклонено и возвращено в очередь" << std::endl;
                } catch (const std::exception& reject_e) {
                    std::cerr << "❌ Ошибка отклонения сообщения: " << reject_e.what() << std::endl;
                }
            }
        }
    }

    json apply_subtitles_to_video(const std::string& video_path, const json& subtitles, const json& settings) {
        try {
            auto start_time = std::chrono::high_resolution_clock::now();
            
            // Генерируем имена файлов
            std::string timestamp = std::to_string(std::time(nullptr));
            std::string srt_file = temp_dir + "/subtitles_" + timestamp + ".srt";
            std::string output_file = output_dir + "/video_with_subs_" + timestamp + ".mp4";
            
            // Создаем SRT файл из данных субтитров
            if (!create_srt_file(subtitles, srt_file)) {
                return json{{"status", "error"}, {"error", "Failed to create SRT file"}};
            }
            
            // Получаем настройки субтитров
            std::string font_name = settings.value("font_name", "Arial");
            int font_size = settings.value("font_size", 24);
            std::string font_color = settings.value("font_color", "white");
            std::string outline_color = settings.value("outline_color", "black");
            int outline_width = settings.value("outline_width", 2);
            std::string position = settings.value("position", "bottom");
            
            // Определяем позицию субтитров
            std::string subtitle_position;
            if (position == "top") {
                subtitle_position = "Alignment=6"; // Top center
            } else if (position == "center") {
                subtitle_position = "Alignment=5"; // Middle center
            } else {
                subtitle_position = "Alignment=2"; // Bottom center
            }
            
            // Путь к шрифту (если есть кастомный шрифт)
            std::string font_path = "";
            std::string font_file_path = fonts_dir + "/" + font_name + ".ttf";
            if (fs::exists(font_file_path)) {
                font_path = font_file_path;
            }
            
            // Собираем FFmpeg команду
            std::string ffmpeg_cmd = "ffmpeg -y -i \"" + video_path + "\" ";
            
            // Используем subtitles фильтр для лучшего качества
            std::string filter_complex = "-vf \"subtitles='" + srt_file + "'";
            
            if (!font_path.empty()) {
                filter_complex += ":fontsdir='" + fonts_dir + "':font='" + font_name + "'";
            }
            
            filter_complex += ":fontsize=" + std::to_string(font_size);
            filter_complex += ":fontcolor=" + font_color;
            filter_complex += ":borderw=" + std::to_string(outline_width);
            filter_complex += ":bordercolor=" + outline_color;
            filter_complex += ":" + subtitle_position;
            
            filter_complex += "\"";
            
            // Добавляем кодирование (используем CPU для стабильности)
            ffmpeg_cmd += filter_complex;
            ffmpeg_cmd += " -c:v libx264 -preset fast -crf 23";
            ffmpeg_cmd += " -c:a copy"; // Копируем аудио без перекодирования
            ffmpeg_cmd += " \"" + output_file + "\"";
            
            std::cout << "🎬 Запуск FFmpeg для наложения субтитров..." << std::endl;
            std::cout << "📋 Команда: " << ffmpeg_cmd.substr(0, 100) << "..." << std::endl;
            
            // Выполняем команду
            int result_code = std::system(ffmpeg_cmd.c_str());
            
            auto end_time = std::chrono::high_resolution_clock::now();
            auto elapsed = std::chrono::duration_cast<std::chrono::seconds>(end_time - start_time);
            
            if (result_code != 0) {
                std::cerr << "❌ FFmpeg завершился с ошибкой: " << result_code << std::endl;
                
                // Очищаем временные файлы
                std::remove(srt_file.c_str());
                
                return json{{"status", "error"}, {"error", "FFmpeg processing failed"}, {"exit_code", result_code}};
            }
            
            // Проверяем, что выходной файл создан
            if (!fs::exists(output_file)) {
                std::cerr << "❌ Выходной файл не создан: " << output_file << std::endl;
                return json{{"status", "error"}, {"error", "Output file not created"}};
            }
            
            // Получаем размер выходного файла
            auto file_size = fs::file_size(output_file);
            
            std::cout << "✅ Видео с субтитрами создано за " << elapsed.count() << " секунд" << std::endl;
            std::cout << "📁 Размер файла: " << (file_size / 1024 / 1024) << " MB" << std::endl;
            
            // Очищаем временный SRT файл
            std::remove(srt_file.c_str());
            
            return json{
                {"status", "success"},
                {"output_file", output_file},
                {"file_size_bytes", file_size},
                {"processing_time_ms", elapsed.count() * 1000},
                {"processing_device", "CPU (FFmpeg)"},
                {"codec_used", "libx264"},
                {"subtitle_format", "SRT"}
            };
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка наложения субтитров: " << e.what() << std::endl;
            return json{{"status", "error"}, {"error", e.what()}};
        }
    }

    bool create_srt_file(const json& subtitles, const std::string& srt_path) {
        try {
            std::ofstream srt_file(srt_path);
            if (!srt_file.is_open()) {
                return false;
            }
            
            int subtitle_index = 1;
            
            // Проверяем формат данных субтитров
            if (subtitles.contains("segments") && subtitles["segments"].is_array()) {
                // Формат от Whisper
                for (const auto& segment : subtitles["segments"]) {
                    double start = segment["start"].get<double>();
                    double end = segment["end"].get<double>();
                    std::string text = segment["text"].get<std::string>();
                    
                    // Убираем лишние пробелы
                    text = trim_string(text);
                    if (text.empty()) continue;
                    
                    srt_file << subtitle_index << std::endl;
                    srt_file << format_srt_timestamp(start) << " --> " << format_srt_timestamp(end) << std::endl;
                    srt_file << text << std::endl;
                    srt_file << std::endl;
                    
                    subtitle_index++;
                }
            } else if (subtitles.is_array()) {
                // Прямой массив сегментов
                for (const auto& segment : subtitles) {
                    if (segment.contains("start") && segment.contains("end") && segment.contains("text")) {
                        double start = segment["start"].get<double>();
                        double end = segment["end"].get<double>();
                        std::string text = segment["text"].get<std::string>();
                        
                        text = trim_string(text);
                        if (text.empty()) continue;
                        
                        srt_file << subtitle_index << std::endl;
                        srt_file << format_srt_timestamp(start) << " --> " << format_srt_timestamp(end) << std::endl;
                        srt_file << text << std::endl;
                        srt_file << std::endl;
                        
                        subtitle_index++;
                    }
                }
            }
            
            srt_file.close();
            
            std::cout << "📝 SRT файл создан: " << (subtitle_index - 1) << " субтитров" << std::endl;
            return true;
            
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка создания SRT файла: " << e.what() << std::endl;
            return false;
        }
    }

    std::string format_srt_timestamp(double seconds) {
        int hours = static_cast<int>(seconds / 3600);
        int minutes = static_cast<int>((seconds - hours * 3600) / 60);
        double secs = seconds - hours * 3600 - minutes * 60;
        int whole_secs = static_cast<int>(secs);
        int millisecs = static_cast<int>((secs - whole_secs) * 1000);
        
        char buffer[20];
        std::sprintf(buffer, "%02d:%02d:%02d,%03d", hours, minutes, whole_secs, millisecs);
        return std::string(buffer);
    }

    std::string trim_string(const std::string& str) {
        size_t start = str.find_first_not_of(" \t\n\r");
        if (start == std::string::npos) return "";
        size_t end = str.find_last_not_of(" \t\n\r");
        return str.substr(start, end - start + 1);
    }

    void send_result(const json& result_data) {
        try {
            std::string result_body = result_data.dump();
            channel->publish("", "video_overlay_results", result_body);
            std::cout << "📤 Результат отправлен в video_overlay_results" << std::endl;
        } catch (const std::exception& e) {
            std::cerr << "❌ Ошибка отправки результата: " << e.what() << std::endl;
        }
    }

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
        std::cout << "🎬 Subtitles Video Overlay Service запущен" << std::endl;
        
        VideoOverlayService service;
        
        if (!service.connect_to_rabbitmq()) {
            std::cerr << "❌ Не удалось подключиться к RabbitMQ" << std::endl;
            return 1;
        }
        
        service.start_consuming();
        
    } catch (const std::exception& e) {
        std::cerr << "❌ Ошибка: " << e.what() << std::endl;
        return 1;
    }
    
    return 0;
}