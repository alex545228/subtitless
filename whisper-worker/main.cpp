#include <iostream>
#include <string>
#include <vector>
#include <fstream>
#include <sstream>
#include <cstdlib>
#include <filesystem>
#include <chrono>
#include <thread>
#include <regex>
#include <cstdio>
#include <memory>
#include <stdexcept>

// HTTP server библиотеки (httplib - header-only)
#include "httplib.h"
#include "json.hpp"

using json = nlohmann::json;
namespace fs = std::filesystem;

class WhisperService {
private:
    std::string whisper_executable = "./whisper.cpp/build/bin/main";
    std::string model_path = "./whisper.cpp/models/ggml-base.bin";
    std::string temp_dir = "./temp";

public:
    WhisperService() {
        // Создаем директорию для временных файлов
        if (!fs::exists(temp_dir)) {
            fs::create_directories(temp_dir);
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

    // Скачивание аудио из видео
    bool download_audio(const std::string& video_url, const std::string& output_path) {
        try {
            std::string cmd;
            
            // Проверяем, это URL или локальный файл
            if (video_url.starts_with("http://") || video_url.starts_with("https://")) {
                // Используем yt-dlp для скачивания
                cmd = "yt-dlp -x --audio-format wav --audio-quality 0 -o \"" + output_path + "\" \"" + video_url + "\"";
            } else {
                // Используем ffmpeg для конвертации локального файла
                cmd = "ffmpeg -i \"" + video_url + "\" -ar 16000 -ac 1 -c:a pcm_s16le \"" + output_path + "\" -y";
            }
            
            std::cout << "Executing: " << cmd << std::endl;
            int result = std::system(cmd.c_str());
            
            return result == 0 && fs::exists(output_path);
        } catch (const std::exception& e) {
            std::cerr << "Error downloading audio: " << e.what() << std::endl;
            return false;
        }
    }

    // Конвертация в нужный формат для whisper
    bool convert_to_whisper_format(const std::string& input_path, const std::string& output_path) {
        try {
            std::string cmd = "ffmpeg -i \"" + input_path + "\" -ar 16000 -ac 1 -c:a pcm_s16le \"" + output_path + "\" -y";
            
            std::cout << "Converting to whisper format: " << cmd << std::endl;
            int result = std::system(cmd.c_str());
            
            return result == 0 && fs::exists(output_path);
        } catch (const std::exception& e) {
            std::cerr << "Error converting audio: " << e.what() << std::endl;
            return false;
        }
    }

    // Транскрипция с whisper.cpp
    json transcribe_audio(const std::string& audio_path, const std::string& language = "auto") {
        try {
            std::string temp_output = temp_dir + "/whisper_output.txt";
            std::string cmd = whisper_executable + " -m " + model_path + " -f \"" + audio_path + "\"";
            
            // Добавляем язык если указан
            if (language != "auto" && !language.empty()) {
                cmd += " -l " + language;
            }
            
            // Добавляем вывод в файл с временными метками
            cmd += " -ot -of \"" + temp_output + "\"";
            
            std::cout << "Running whisper: " << cmd << std::endl;
            
            auto start_time = std::chrono::high_resolution_clock::now();
            int result = std::system(cmd.c_str());
            auto end_time = std::chrono::high_resolution_clock::now();
            
            auto duration = std::chrono::duration_cast<std::chrono::milliseconds>(end_time - start_time);
            
            if (result != 0) {
                return {
                    {"status", "error"},
                    {"message", "Whisper transcription failed"}
                };
            }

            // Читаем результат
            return parse_whisper_output(temp_output + ".txt", duration.count());
            
        } catch (const std::exception& e) {
            return {
                {"status", "error"},
                {"message", std::string("Transcription error: ") + e.what()}
            };
        }
    }

    // Парсинг вывода whisper
    json parse_whisper_output(const std::string& output_file, long processing_time_ms) {
        try {
            if (!fs::exists(output_file)) {
                return {
                    {"status", "error"},
                    {"message", "Whisper output file not found"}
                };
            }

            std::ifstream file(output_file);
            std::string line;
            json segments = json::array();
            std::string full_text = "";
            
            // Regex для парсинга временных меток: [00:00:00.000 --> 00:00:05.000] текст
            std::regex timestamp_regex(R"(\[(\d{2}):(\d{2}):(\d{2})\.(\d{3}) --> (\d{2}):(\d{2}):(\d{2})\.(\d{3})\]\s*(.+))");
            
            while (std::getline(file, line)) {
                std::smatch matches;
                if (std::regex_match(line, matches, timestamp_regex)) {
                    // Парсим временные метки
                    int start_h = std::stoi(matches[1]);
                    int start_m = std::stoi(matches[2]);
                    int start_s = std::stoi(matches[3]);
                    int start_ms = std::stoi(matches[4]);
                    
                    int end_h = std::stoi(matches[5]);
                    int end_m = std::stoi(matches[6]);
                    int end_s = std::stoi(matches[7]);
                    int end_ms = std::stoi(matches[8]);
                    
                    double start_time = start_h * 3600.0 + start_m * 60.0 + start_s + start_ms / 1000.0;
                    double end_time = end_h * 3600.0 + end_m * 60.0 + end_s + end_ms / 1000.0;
                    
                    std::string text = matches[9];
                    
                    json segment = {
                        {"start", start_time},
                        {"end", end_time},
                        {"text", text}
                    };
                    
                    segments.push_back(segment);
                    full_text += text + " ";
                }
            }
            
            // Генерируем VTT
            std::string vtt_content = generate_vtt(segments);
            
            return {
                {"status", "success"},
                {"segments", segments},
                {"full_text", full_text},
                {"vtt", vtt_content},
                {"processing_time_ms", processing_time_ms},
                {"language", "detected"} // whisper.cpp не всегда возвращает язык
            };
            
        } catch (const std::exception& e) {
            return {
                {"status", "error"},
                {"message", std::string("Error parsing whisper output: ") + e.what()}
            };
        }
    }

    // Генерация VTT формата
    std::string generate_vtt(const json& segments) {
        std::ostringstream vtt;
        vtt << "WEBVTT\n\n";
        
        for (const auto& segment : segments) {
            double start = segment["start"];
            double end = segment["end"];
            std::string text = segment["text"];
            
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

    // Очистка временных файлов
    void cleanup_temp_files(const std::string& base_name) {
        try {
            std::vector<std::string> extensions = {".wav", ".txt", ".vtt", ".srt"};
            for (const auto& ext : extensions) {
                std::string file_path = base_name + ext;
                if (fs::exists(file_path)) {
                    fs::remove(file_path);
                }
            }
        } catch (const std::exception& e) {
            std::cerr << "Error cleaning up temp files: " << e.what() << std::endl;
        }
    }
};

int main() {
    WhisperService whisper_service;
    httplib::Server server;
    
    // Настройка CORS
    server.set_pre_routing_handler([](const httplib::Request& req, httplib::Response& res) {
        res.set_header("Access-Control-Allow-Origin", "*");
        res.set_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS");
        res.set_header("Access-Control-Allow-Headers", "Content-Type");
        return httplib::Server::HandlerResponse::Unhandled;
    });

    // Health check endpoint
    server.Get("/health", [](const httplib::Request&, httplib::Response& res) {
        json response = {
            {"status", "healthy"},
            {"service", "whisper-cpp-transcription"},
            {"timestamp", std::chrono::duration_cast<std::chrono::seconds>(
                std::chrono::system_clock::now().time_since_epoch()).count()}
        };
        res.set_content(response.dump(), "application/json");
    });

    // Transcription endpoint
    server.Post("/transcribe", [&whisper_service](const httplib::Request& req, httplib::Response& res) {
        try {
            // Парсим JSON запрос
            json request_data = json::parse(req.body);
            
            if (!request_data.contains("video_url")) {
                json error_response = {
                    {"status", "error"},
                    {"message", "video_url is required"}
                };
                res.status = 400;
                res.set_content(error_response.dump(), "application/json");
                return;
            }
            
            std::string video_url = request_data["video_url"];
            std::string language = request_data.value("language", "auto");
            
            // Генерируем уникальные имена файлов
            auto timestamp = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::system_clock::now().time_since_epoch()).count();
            
            std::string base_filename = "./temp/audio_" + std::to_string(timestamp);
            std::string downloaded_audio = base_filename + "_downloaded.wav";
            std::string processed_audio = base_filename + "_16bit.wav";
            
            // Скачиваем аудио
            if (!whisper_service.download_audio(video_url, downloaded_audio)) {
                json error_response = {
                    {"status", "error"},
                    {"message", "Failed to download/extract audio from video"}
                };
                res.status = 500;
                res.set_content(error_response.dump(), "application/json");
                return;
            }
            
            // Конвертируем в формат для whisper
            if (!whisper_service.convert_to_whisper_format(downloaded_audio, processed_audio)) {
                json error_response = {
                    {"status", "error"},
                    {"message", "Failed to convert audio to whisper format"}
                };
                res.status = 500;
                res.set_content(error_response.dump(), "application/json");
                whisper_service.cleanup_temp_files(base_filename);
                return;
            }
            
            // Транскрибируем
            json result = whisper_service.transcribe_audio(processed_audio, language);
            
            // Очищаем временные файлы
            whisper_service.cleanup_temp_files(base_filename);
            
            res.set_content(result.dump(), "application/json");
            
        } catch (const std::exception& e) {
            json error_response = {
                {"status", "error"},
                {"message", std::string("Internal server error: ") + e.what()}
            };
            res.status = 500;
            res.set_content(error_response.dump(), "application/json");
        }
    });

    // Запуск сервера
    std::cout << "Starting Whisper.cpp service on http://0.0.0.0:5000" << std::endl;
    std::cout << "Health check: http://localhost:5000/health" << std::endl;
    std::cout << "Transcription: POST http://localhost:5000/transcribe" << std::endl;
    
    if (!server.listen("0.0.0.0", 5000)) {
        std::cerr << "Failed to start server!" << std::endl;
        return 1;
    }
    
    return 0;
}
