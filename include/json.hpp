#pragma once

#include <string>
#include <map>
#include <vector>
#include <variant>
#include <sstream>
#include <stdexcept>

namespace nlohmann {

class json {
public:
    using value_type = std::variant<
        std::nullptr_t,
        bool,
        int,
        long,
        double,
        std::string,
        std::vector<json>,
        std::map<std::string, json>
    >;
    
private:
    value_type value_;
    
public:
    // Конструкторы
    json() : value_(nullptr) {}
    json(std::nullptr_t) : value_(nullptr) {}
    json(bool b) : value_(b) {}
    json(int i) : value_(i) {}
    json(long l) : value_(l) {}
    json(double d) : value_(d) {}
    json(const char* s) : value_(std::string(s)) {}
    json(const std::string& s) : value_(s) {}
    json(const std::vector<json>& arr) : value_(arr) {}
    json(const std::map<std::string, json>& obj) : value_(obj) {}
    json(std::initializer_list<std::pair<std::string, json>> init) {
        std::map<std::string, json> obj;
        for (const auto& pair : init) {
            obj[pair.first] = pair.second;
        }
        value_ = obj;
    }
    
    // Статические методы
    static json array() {
        return json(std::vector<json>{});
    }
    
    static json object() {
        return json(std::map<std::string, json>{});
    }
    
    static json parse(const std::string& str) {
        // Упрощенный парсер - в реальности нужен полноценный JSON парсер
        json result;
        if (str == "null") result = nullptr;
        else if (str == "true") result = true;
        else if (str == "false") result = false;
        else if (str.front() == '"' && str.back() == '"') {
            result = str.substr(1, str.length() - 2);
        }
        else {
            try {
                if (str.find('.') != std::string::npos) {
                    result = std::stod(str);
                } else {
                    result = std::stoi(str);
                }
            } catch (...) {
                result = str; // Fallback to string
            }
        }
        return result;
    }
    
    // Операторы доступа
    json& operator[](const std::string& key) {
        if (!std::holds_alternative<std::map<std::string, json>>(value_)) {
            value_ = std::map<std::string, json>{};
        }
        return std::get<std::map<std::string, json>>(value_)[key];
    }
    
    const json& operator[](const std::string& key) const {
        if (auto* obj = std::get_if<std::map<std::string, json>>(&value_)) {
            auto it = obj->find(key);
            if (it != obj->end()) {
                return it->second;
            }
        }
        throw std::runtime_error("Key not found: " + key);
    }
    
    json& operator[](size_t index) {
        if (!std::holds_alternative<std::vector<json>>(value_)) {
            value_ = std::vector<json>{};
        }
        auto& arr = std::get<std::vector<json>>(value_);
        if (index >= arr.size()) {
            arr.resize(index + 1);
        }
        return arr[index];
    }
    
    // Методы проверки
    bool contains(const std::string& key) const {
        if (auto* obj = std::get_if<std::map<std::string, json>>(&value_)) {
            return obj->find(key) != obj->end();
        }
        return false;
    }
    
    bool is_null() const { return std::holds_alternative<std::nullptr_t>(value_); }
    bool is_boolean() const { return std::holds_alternative<bool>(value_); }
    bool is_number() const { return std::holds_alternative<int>(value_) || std::holds_alternative<long>(value_) || std::holds_alternative<double>(value_); }
    bool is_string() const { return std::holds_alternative<std::string>(value_); }
    bool is_array() const { return std::holds_alternative<std::vector<json>>(value_); }
    bool is_object() const { return std::holds_alternative<std::map<std::string, json>>(value_); }
    
    // Методы получения значений
    template<typename T>
    T value(const std::string& key, const T& default_value) const {
        if (contains(key)) {
            return static_cast<T>(operator[](key));
        }
        return default_value;
    }
    
    // Методы добавления
    void push_back(const json& item) {
        if (!std::holds_alternative<std::vector<json>>(value_)) {
            value_ = std::vector<json>{};
        }
        std::get<std::vector<json>>(value_).push_back(item);
    }
    
    // Операторы преобразования
    operator bool() const {
        if (auto* b = std::get_if<bool>(&value_)) return *b;
        return false;
    }
    
    operator int() const {
        if (auto* i = std::get_if<int>(&value_)) return *i;
        if (auto* l = std::get_if<long>(&value_)) return static_cast<int>(*l);
        if (auto* d = std::get_if<double>(&value_)) return static_cast<int>(*d);
        return 0;
    }
    
    operator long() const {
        if (auto* l = std::get_if<long>(&value_)) return *l;
        if (auto* i = std::get_if<int>(&value_)) return static_cast<long>(*i);
        if (auto* d = std::get_if<double>(&value_)) return static_cast<long>(*d);
        return 0L;
    }
    
    operator double() const {
        if (auto* d = std::get_if<double>(&value_)) return *d;
        if (auto* i = std::get_if<int>(&value_)) return static_cast<double>(*i);
        if (auto* l = std::get_if<long>(&value_)) return static_cast<double>(*l);
        return 0.0;
    }
    
    operator std::string() const {
        if (auto* s = std::get_if<std::string>(&value_)) return *s;
        return "";
    }
    
    // Сериализация в строку
    std::string dump(int indent = -1) const {
        std::ostringstream oss;
        serialize(oss, *this, 0, indent);
        return oss.str();
    }
    
    // Итераторы для массивов
    auto begin() const {
        if (auto* arr = std::get_if<std::vector<json>>(&value_)) {
            return arr->begin();
        }
        throw std::runtime_error("Not an array");
    }
    
    auto end() const {
        if (auto* arr = std::get_if<std::vector<json>>(&value_)) {
            return arr->end();
        }
        throw std::runtime_error("Not an array");
    }

private:
    void serialize(std::ostringstream& oss, const json& j, int current_indent, int indent_size) const {
        std::visit([&](const auto& value) {
            using T = std::decay_t<decltype(value)>;
            if constexpr (std::is_same_v<T, std::nullptr_t>) {
                oss << "null";
            } else if constexpr (std::is_same_v<T, bool>) {
                oss << (value ? "true" : "false");
            } else if constexpr (std::is_arithmetic_v<T>) {
                oss << value;
            } else if constexpr (std::is_same_v<T, std::string>) {
                oss << "\"" << value << "\"";
            } else if constexpr (std::is_same_v<T, std::vector<json>>) {
                oss << "[";
                for (size_t i = 0; i < value.size(); ++i) {
                    if (i > 0) oss << ",";
                    if (indent_size > 0) oss << "\n" << std::string(current_indent + indent_size, ' ');
                    serialize(oss, value[i], current_indent + indent_size, indent_size);
                }
                if (indent_size > 0 && !value.empty()) oss << "\n" << std::string(current_indent, ' ');
                oss << "]";
            } else if constexpr (std::is_same_v<T, std::map<std::string, json>>) {
                oss << "{";
                bool first = true;
                for (const auto& [key, val] : value) {
                    if (!first) oss << ",";
                    if (indent_size > 0) oss << "\n" << std::string(current_indent + indent_size, ' ');
                    oss << "\"" << key << "\":";
                    if (indent_size > 0) oss << " ";
                    serialize(oss, val, current_indent + indent_size, indent_size);
                    first = false;
                }
                if (indent_size > 0 && !value.empty()) oss << "\n" << std::string(current_indent, ' ');
                oss << "}";
            }
        }, j.value_);
    }
};

} // namespace nlohmann
