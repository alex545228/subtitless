#pragma once

#include <string>
#include <map>
#include <functional>
#include <thread>
#include <iostream>
#include <sstream>
#include <vector>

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

namespace httplib {

struct Request {
    std::string method;
    std::string path;
    std::map<std::string, std::string> headers;
    std::string body;
};

struct Response {
    int status = 200;
    std::map<std::string, std::string> headers;
    std::string body;
    
    void set_content(const std::string& content, const std::string& content_type) {
        body = content;
        headers["Content-Type"] = content_type;
        headers["Content-Length"] = std::to_string(content.length());
    }
    
    void set_header(const std::string& key, const std::string& value) {
        headers[key] = value;
    }
};

class Server {
public:
    using Handler = std::function<void(const Request&, Response&)>;
    using PreRoutingHandler = std::function<HandlerResponse(const Request&, Response&)>;
    
    enum class HandlerResponse {
        Handled,
        Unhandled
    };
    
private:
    std::map<std::string, Handler> get_handlers;
    std::map<std::string, Handler> post_handlers;
    PreRoutingHandler pre_routing_handler;
    
public:
    void Get(const std::string& pattern, Handler handler) {
        get_handlers[pattern] = handler;
    }
    
    void Post(const std::string& pattern, Handler handler) {
        post_handlers[pattern] = handler;
    }
    
    void set_pre_routing_handler(PreRoutingHandler handler) {
        pre_routing_handler = handler;
    }
    
    bool listen(const std::string& host, int port) {
        std::cout << "Simple HTTP server starting on " << host << ":" << port << std::endl;
        std::cout << "Note: This is a simplified implementation for demonstration." << std::endl;
        std::cout << "For production use, consider using a proper HTTP library like cpp-httplib." << std::endl;
        
        // Здесь должна быть реальная реализация HTTP сервера
        // Для демонстрации просто запускаем бесконечный цикл
        while (true) {
            std::this_thread::sleep_for(std::chrono::seconds(1));
            // В реальной реализации здесь был бы accept() и обработка запросов
        }
        
        return true;
    }
};

} // namespace httplib
