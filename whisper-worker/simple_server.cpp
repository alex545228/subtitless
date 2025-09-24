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
#include <unordered_map>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
#pragma comment(lib, "ws2_32.lib")
#else
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <unistd.h>
#endif

namespace fs = std::filesystem;

class SimpleHTTPServer {
private:
    int port;
    int server_socket;
    
public:
    SimpleHTTPServer(int p) : port(p), server_socket(-1) {}
    
    bool start() {
#ifdef _WIN32
        WSADATA wsaData;
        if (WSAStartup(MAKEWORD(2, 2), &wsaData) != 0) {
            return false;
        }
#endif
        
        server_socket = socket(AF_INET, SOCK_STREAM, 0);
        if (server_socket < 0) {
            return false;
        }
        
        int opt = 1;
        setsockopt(server_socket, SOL_SOCKET, SO_REUSEADDR, (char*)&opt, sizeof(opt));
        
        sockaddr_in address;
        address.sin_family = AF_INET;
        address.sin_addr.s_addr = INADDR_ANY;
        address.sin_port = htons(port);
        
        if (bind(server_socket, (struct sockaddr*)&address, sizeof(address)) < 0) {
            return false;
        }
        
        if (listen(server_socket, 3) < 0) {
            return false;
        }
        
        std::cout << "Whisper service started on port " << port << std::endl;
        return true;
    }
    
    void run() {
        while (true) {
            sockaddr_in client_addr;
            socklen_t client_len = sizeof(client_addr);
            int client_socket = accept(server_socket, (struct sockaddr*)&client_addr, &client_len);
            
            if (client_socket < 0) continue;
            
            handle_request(client_socket);
            
#ifdef _WIN32
            closesocket(client_socket);
#else
            close(client_socket);
#endif
        }
    }
    
private:
    void handle_request(int client_socket) {
        char buffer[4096] = {0};
        recv(client_socket, buffer, sizeof(buffer) - 1, 0);
        
        std::string request(buffer);
        std::string response;
        
        if (request.find("GET /health") != std::string::npos) {
            response = "HTTP/1.1 200 OK\r\n"
                      "Content-Type: application/json\r\n"
                      "Access-Control-Allow-Origin: *\r\n"
                      "\r\n"
                      "{\"status\": \"ok\", \"service\": \"whisper\"}\r\n";
        }
        else if (request.find("POST /transcribe") != std::string::npos) {
            // Извлекаем JSON из тела запроса
            size_t body_start = request.find("\r\n\r\n");
            if (body_start != std::string::npos) {
                std::string body = request.substr(body_start + 4);
                response = handle_transcribe(body);
            } else {
                response = "HTTP/1.1 400 Bad Request\r\n"
                          "Content-Type: application/json\r\n"
                          "Access-Control-Allow-Origin: *\r\n"
                          "\r\n"
                          "{\"error\": \"No request body\"}\r\n";
            }
        }
        else if (request.find("OPTIONS") != std::string::npos) {
            response = "HTTP/1.1 200 OK\r\n"
                      "Access-Control-Allow-Origin: *\r\n"
                      "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n"
                      "Access-Control-Allow-Headers: Content-Type\r\n"
                      "\r\n";
        }
        else {
            response = "HTTP/1.1 404 Not Found\r\n"
                      "Content-Type: application/json\r\n"
                      "Access-Control-Allow-Origin: *\r\n"
                      "\r\n"
                      "{\"error\": \"Not found\"}\r\n";
        }
        
        send(client_socket, response.c_str(), response.length(), 0);
    }
    
    std::string handle_transcribe(const std::string& json_body) {
        try {
            // Простой парсер JSON для извлечения video_url
            std::string video_url;
            size_t url_pos = json_body.find("\"video_url\"");
            if (url_pos != std::string::npos) {
                size_t colon_pos = json_body.find(":", url_pos);
                size_t quote_start = json_body.find("\"", colon_pos);
                size_t quote_end = json_body.find("\"", quote_start + 1);
                if (quote_start != std::string::npos && quote_end != std::string::npos) {
                    video_url = json_body.substr(quote_start + 1, quote_end - quote_start - 1);
                }
            }
            
            if (video_url.empty()) {
                return "HTTP/1.1 400 Bad Request\r\n"
                       "Content-Type: application/json\r\n"
                       "Access-Control-Allow-Origin: *\r\n"
                       "\r\n"
                       "{\"error\": \"Missing video_url\"}\r\n";
            }
            
            // Извлекаем язык из JSON
            std::string language = "auto";
            size_t lang_pos = json_body.find("\"language\"");
            if (lang_pos != std::string::npos) {
                size_t colon_pos = json_body.find(":", lang_pos);
                size_t quote_start = json_body.find("\"", colon_pos);
                size_t quote_end = json_body.find("\"", quote_start + 1);
                if (quote_start != std::string::npos && quote_end != std::string::npos) {
                    language = json_body.substr(quote_start + 1, quote_end - quote_start - 1);
                }
            }
            
            std::string result = transcribe_video(video_url, language);
            
            return "HTTP/1.1 200 OK\r\n"
                   "Content-Type: application/json\r\n"
                   "Access-Control-Allow-Origin: *\r\n"
                   "\r\n" + result + "\r\n";
                   
        } catch (const std::exception& e) {
            return "HTTP/1.1 500 Internal Server Error\r\n"
                   "Content-Type: application/json\r\n"
                   "Access-Control-Allow-Origin: *\r\n"
                   "\r\n"
                   "{\"error\": \"" + std::string(e.what()) + "\"}\r\n";
        }
    }
    
    std::string transcribe_video(const std::string& video_url, const std::string& language = "auto") {
        std::string temp_id = std::to_string(std::chrono::system_clock::now().time_since_epoch().count());
        std::string audio_file = "./temp/audio_" + temp_id + ".wav";
        
        // Создаем temp директорию если не существует
        if (!fs::exists("./temp")) {
            fs::create_directories("./temp");
        }
        
        // Скачиваем и конвертируем аудио
        std::string download_cmd = "yt-dlp -x --audio-format wav --output \"" + audio_file + "\" \"" + video_url + "\"";
        int download_result = system(download_cmd.c_str());
        
        if (download_result != 0) {
            return "{\"error\": \"Failed to download audio\"}";
        }
        
        if (!fs::exists(audio_file)) {
            return "{\"error\": \"Audio file not created\"}";
        }
        
        // Транскрибируем с помощью whisper.cpp
        std::string whisper_cmd = "./whisper.cpp/build/bin/whisper-cli -m ./whisper.cpp/models/ggml-base.bin -f \"" + audio_file + "\" -oj";
        if (language != "auto" && language != "en") {
            whisper_cmd += " -l " + language;
        }
        std::string transcription = exec_command(whisper_cmd);
        
        // Читаем JSON файл, созданный whisper
        std::string json_file = audio_file + ".json";
        std::ifstream json_stream(json_file);
        std::string json_content;
        
        if (json_stream.is_open()) {
            std::stringstream buffer;
            buffer << json_stream.rdbuf();
            json_content = buffer.str();
            json_stream.close();
            
            // Удаляем временные файлы
            fs::remove(audio_file);
            fs::remove(json_file);
        } else {
            // Удаляем временный аудио файл
            fs::remove(audio_file);
            return "{\"error\": \"Failed to read transcription JSON\"}";
        }
        
        if (json_content.empty()) {
            return "{\"error\": \"Empty transcription result\"}";
        }
        
        return json_content;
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
};

int main() {
    SimpleHTTPServer server(5000);
    
    if (!server.start()) {
        std::cerr << "Failed to start server" << std::endl;
        return 1;
    }
    
    std::cout << "Whisper service running on http://localhost:5000" << std::endl;
    std::cout << "Endpoints:" << std::endl;
    std::cout << "  GET /health - health check" << std::endl;
    std::cout << "  POST /transcribe - transcribe video" << std::endl;
    
    server.run();
    
    return 0;
}
