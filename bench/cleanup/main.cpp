// Dictation cleanup through the OpenAI API. stdin: transcript. stdout: cleaned text.
//
// The instructions are in system-prompt.md beside this program. On any failure it exits nonzero
// and writes nothing to stdout, so that GRUVE delivers the raw transcript instead.
//
//   CLEANUP_TIMINGS=1   also write one line of JSON with timings to stderr
//   --replay FILE       read a recorded event stream instead of calling OpenAI; needs no key

#include <curl/curl.h>
#include <fcntl.h>
#include <openssl/evp.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <ctime>
#include <exception>
#include <filesystem>
#include <nlohmann/json.hpp>
#include <optional>
#include <stdexcept>
#include <string>
#include <string_view>

// Fixed at build time. Override only in an isolated build with synthetic keys for a loopback test.
#ifndef API_URL
#define API_URL "https://api.openai.com/v1/responses"
#endif
// A folder of certificates named by their hash, of which OpenSSL reads only the one it needs.
#ifndef CA_FOLDER
#define CA_FOLDER "/etc/ssl/certs"
#endif

namespace {

using json = nlohmann::json;
using Clock = std::chrono::steady_clock;

constexpr const char* MODEL = "gpt-6-luna";
constexpr const char* EFFORT = "low";
constexpr const char* TIER = "priority";
constexpr long CONNECT_TIMEOUT_MS = 10'000;
constexpr long TIMEOUT_MS = 55'000;  // Leave time to report a timeout before GRUVE ends the filter.

constexpr size_t MAX_KEY_FILE = 16 << 10;
constexpr size_t MAX_PROMPT = 1 << 20;
constexpr size_t MAX_TRANSCRIPT = 256 << 10;
constexpr size_t MAX_ERROR_BODY = 64 << 10;
constexpr size_t MAX_EVENT = 4 << 20;
constexpr size_t MAX_STREAM = 32 << 20;

// The message is shown to the person, so it never contains speech, the key or a server's own words.
struct Failure : std::runtime_error {
    using std::runtime_error::runtime_error;
};

struct Timings {
    Clock::time_point start = Clock::now();
    json values = json::object();

    void add(const char* name, double ms) { values[name] = std::round(ms * 1000) / 1000; }
    void mark(const char* name) {
        add(name, std::chrono::duration<double, std::milli>(Clock::now() - start).count());
    }
};

// ---- files ------------------------------------------------------------------

class File {
public:
    explicit File(int fd) : fd_(fd) {}
    File(const File&) = delete;
    File& operator=(const File&) = delete;
    ~File() {
        if (fd_ >= 0) close(fd_);
    }
    explicit operator bool() const { return fd_ >= 0; }
    int get() const { return fd_; }

private:
    int fd_;
};

std::string read_all(int fd, size_t limit, const std::string& what) {
    std::string data;
    std::array<char, 16 << 10> chunk;
    while (true) {
        const ssize_t count = read(fd, chunk.data(), chunk.size());
        if (count < 0 && errno == EINTR) continue;
        if (count < 0) throw Failure("cannot read " + what);
        if (count == 0) return data;
        if (data.size() + count > limit) throw Failure(what + " is too large");
        data.append(chunk.data(), count);
    }
}

bool write_all(int fd, std::string_view data) {
    while (!data.empty()) {
        const ssize_t count = write(fd, data.data(), data.size());
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return false;
        data.remove_prefix(count);
    }
    return true;
}

std::string read_prompt() {
    const auto path = std::filesystem::read_symlink("/proc/self/exe").parent_path() / "system-prompt.md";
    const File file(open(path.c_str(), O_RDONLY | O_CLOEXEC));
    if (!file) throw Failure("cannot open system-prompt.md beside the program");
    return read_all(file.get(), MAX_PROMPT, "system-prompt.md");
}

// ---- key --------------------------------------------------------------------

const Failure BAD_KEY("the stored OpenAI key is unusable; sign in to OpenAI again");

// Refuses everything but the one canonical encoding, as core/signin/keys.py does.
std::string decode_base64(const std::string& encoded) {
    if (encoded.empty() || encoded.size() % 4) throw BAD_KEY;
    const auto* input = reinterpret_cast<const unsigned char*>(encoded.data());
    std::string raw(encoded.size() / 4 * 3, '\0');
    const auto size = EVP_DecodeBlock(reinterpret_cast<unsigned char*>(raw.data()), input, encoded.size());
    if (size != static_cast<int>(raw.size())) throw BAD_KEY;
    raw.resize(raw.size() - (encoded.ends_with("==") ? 2 : encoded.ends_with('=') ? 1 : 0));

    std::string again(encoded.size() + 1, '\0');  // EVP_EncodeBlock ends with a NUL.
    EVP_EncodeBlock(reinterpret_cast<unsigned char*>(again.data()),
                    reinterpret_cast<const unsigned char*>(raw.data()), raw.size());
    again.pop_back();
    if (again != encoded) throw BAD_KEY;
    return raw;
}

void require_private(const File& file, mode_t type, mode_t permissions) {
    struct stat about;
    if (fstat(file.get(), &about) || about.st_mode != (type | permissions) || about.st_uid != getuid()) {
        throw Failure("the OpenAI key or its folder is not private to you");
    }
}

// Nothing if there is no key there. One that is there but unsafe is an error, not a reason to look elsewhere.
std::optional<std::string> read_key(const std::filesystem::path& folder_path) {
    constexpr int FLAGS = O_RDONLY | O_NOFOLLOW | O_CLOEXEC;
    const File folder(open(folder_path.c_str(), FLAGS | O_DIRECTORY));
    if (!folder && errno == ENOENT) return {};
    if (!folder) throw Failure("cannot open the folder of the OpenAI key");
    require_private(folder, S_IFDIR, 0700);

    const File file(openat(folder.get(), "openai.b64", FLAGS | O_NONBLOCK));
    if (!file && errno == ENOENT) return {};
    if (!file) throw Failure("cannot open the OpenAI key");
    require_private(file, S_IFREG, 0600);

    const std::string key = decode_base64(decode_base64(read_all(file.get(), MAX_KEY_FILE, "the OpenAI key")));
    const bool printable = std::ranges::all_of(key, [](unsigned char c) { return c >= 33 && c <= 126; });
    if (key.empty() || !printable || std::string_view("{[\"").contains(key.front())) throw BAD_KEY;
    return key;
}

std::string load_key() {
    std::filesystem::path config;
    if (const char* set = std::getenv("XDG_CONFIG_HOME"); set && *set) {
        config = set;
    } else if (const char* home = std::getenv("HOME"); home && *home) {
        config = std::filesystem::path(home) / ".config";
    } else {
        throw Failure("neither XDG_CONFIG_HOME nor HOME is set");
    }
    const auto current = config / "gruve";
    const auto old = config / "bnuuy-stt";
    const auto populated = [](const std::filesystem::path& root) {
        for (const auto* name : {"keys", "presets", "config.toml", "active-preset", "input-methods"}) {
            if (std::filesystem::exists(std::filesystem::symlink_status(root / name))) return true;
        }
        return false;
    };
    const bool separate = std::filesystem::is_directory(old) &&
                          (!std::filesystem::is_directory(current) || !std::filesystem::equivalent(current, old));
    const bool legacy = separate && populated(old);
    if (legacy && populated(current)) throw Failure("two settings folders, check gruve migrate");
    if (auto key = read_key((legacy ? old : current) / "keys")) return *key;
    throw Failure("no OpenAI key is stored; sign in to OpenAI");
}

// ---- text -------------------------------------------------------------------

// What Python's str.strip() removes, so that this and the Python filter agree.
std::string_view strip(std::string_view text) {
    static constexpr std::string_view SPACES[] = {
        " ", "\n", "\t", "\r", "\v", "\f", "\x1c", "\x1d", "\x1e", "\x1f",
        "\u0085", "\u00a0", "\u1680", "\u2000", "\u2001", "\u2002", "\u2003", "\u2004", "\u2005", "\u2006",
        "\u2007", "\u2008", "\u2009", "\u200a", "\u2028", "\u2029", "\u202f", "\u205f", "\u3000"};
    const auto trim = [&](auto matches, auto remove) {
        while (true) {
            const auto found = std::ranges::find_if(SPACES, matches);
            if (found == std::end(SPACES)) return;
            remove(found->size());
        }
    };
    trim([&](auto space) { return text.starts_with(space); }, [&](size_t size) { text.remove_prefix(size); });
    trim([&](auto space) { return text.ends_with(space); }, [&](size_t size) { text.remove_suffix(size); });
    return text;
}

std::string_view unwrap(std::string_view answer) {
    constexpr std::string_view OPENING = "<transcript>", CLOSING = "</transcript>";
    answer = strip(answer);
    if (answer.starts_with(OPENING)) answer.remove_prefix(OPENING.size());
    if (answer.ends_with(CLOSING)) answer.remove_suffix(CLOSING.size());
    return strip(answer);
}

std::string make_request(const std::string& prompt, std::string_view transcript) {
    const std::string text = "<transcript>\n" + std::string(transcript) + "\n</transcript>";
    const json content = {{"type", "input_text"}, {"text", text}};
    const json message = {{"role", "user"}, {"content", json::array({content})}};
    const json body = {{"model", MODEL},   {"instructions", prompt},       {"input", json::array({message})},
                       {"stream", true},   {"store", false},               {"reasoning", {{"effort", EFFORT}}},
                       {"service_tier", TIER}};
    return body.dump();  // Throws if the text is not UTF-8.
}

// Something a server sent, if it is a plain word such as an error code.
std::string plain_word(const json& value) {
    if (!value.is_string()) return {};
    const auto& word = value.get_ref<const std::string&>();
    const bool plain = std::ranges::all_of(word, [](char c) { return (c >= 'a' && c <= 'z') || c == '_'; });
    return plain && word.size() <= 64 ? word : "";
}

// ---- answer -----------------------------------------------------------------

// Collects the answer from server-sent events. It counts only once OpenAI has said that it is complete.
class Answer {
public:
    explicit Answer(Timings& timings) : timings_(timings) {}

    bool complete() const { return complete_; }
    const std::string& text() const { return text_; }

    void feed(std::string_view bytes) {
        received_ += bytes.size();
        if (received_ > MAX_STREAM) throw Failure("OpenAI sent too much data");
        size_t searched = pending_.size();
        pending_ += bytes;

        size_t begin = 0;
        for (size_t end; !complete_ && (end = pending_.find('\n', searched)) != std::string::npos;) {
            std::string_view line(pending_.data() + begin, end - begin);
            if (line.ends_with('\r')) line.remove_suffix(1);
            take_line(line);
            begin = searched = end + 1;
        }
        pending_.erase(0, begin);
        if (pending_.size() + data_.size() > MAX_EVENT) throw Failure("OpenAI sent an event that is too large");
    }

private:
    void take_line(std::string_view line) {
        if (line.empty()) {
            if (!data_.empty() && data_ != "[DONE]\n") take_event(json::parse(data_));
            data_.clear();
        } else if (line.starts_with("data:")) {
            line.remove_prefix(5);
            if (line.starts_with(' ')) line.remove_prefix(1);
            data_.append(line).push_back('\n');
        }
    }

    void take_event(const json& event) {
        const auto& type = event.at("type").get_ref<const std::string&>();
        if (type == "response.output_text.delta") {
            if (text_.empty()) timings_.mark("first_text_ms");
            text_ += event.at("delta").get_ref<const std::string&>();
        } else if (type == "response.output_text.done") {
            done_ = true;
            finished_ += event.at("text").get_ref<const std::string&>();
            timings_.mark("text_done_ms");
        } else if (type == "response.completed") {
            finish(event.at("response"));
        } else if (type == "error" || type == "response.failed" || type == "response.incomplete") {
            fail(event);
        } else if (type.starts_with("response.refusal.")) {
            throw Failure("the model refused");
        }
    }

    [[noreturn]] static void fail(const json& event) {
        const json response = event.value("response", json::object());
        for (const json& source : {event, event.value("error", json()), response.value("error", json())}) {
            if (!source.is_object()) continue;
            if (const auto code = plain_word(source.value("code", json())); !code.empty()) {
                throw Failure("OpenAI reported an error: " + code);
            }
        }
        const json details = response.value("incomplete_details", json());
        const auto reason = details.is_object() ? plain_word(details.value("reason", json())) : "";
        throw Failure("OpenAI did not finish the answer" + (reason.empty() ? "" : ": " + reason));
    }

    void finish(const json& response) {
        if (response.at("status") != "completed" || !response.value("error", json()).is_null()) {
            throw Failure("OpenAI did not finish the answer");
        }
        // The last event repeats the answer. A difference means that part of the stream was lost.
        std::string repeated;
        for (const json& item : response.value("output", json::array())) {
            if (item.at("type") != "message") continue;
            if (item.value("status", "completed") != "completed")
                throw Failure("OpenAI did not finish the answer");
            for (const json& part : item.at("content")) {
                if (part.at("type") != "output_text") throw Failure("the model refused");
                repeated += part.at("text").get_ref<const std::string&>();
            }
        }
        if (repeated != text_ || (done_ && finished_ != text_)) throw Failure("part of the answer was lost");

        timings_.mark("completed_ms");
        timings_.values["served_tier"] = plain_word(response.value("service_tier", json()));
        if (const auto usage = response.find("usage"); usage != response.end() && usage->is_object()) {
            // Diagnostics must never copy free-form response fields.
            for (const auto* name : {"input_tokens", "output_tokens", "total_tokens"}) {
                if (usage->contains(name) && usage->at(name).is_number_unsigned())
                    timings_.values["usage"][name] = usage->at(name);
            }
            const auto details = usage->find("input_tokens_details");
            if (details != usage->end() && details->contains("cached_tokens") &&
                details->at("cached_tokens").is_number_unsigned())
                timings_.values["usage"]["input_tokens_details"]["cached_tokens"] = details->at("cached_tokens");
        }
        complete_ = true;
    }

    Timings& timings_;
    std::string pending_;  // after the last whole line
    std::string data_;     // of the event being received
    std::string text_;
    size_t received_ = 0;
    std::string finished_;
    bool done_ = false;
    bool complete_ = false;
};

void replay(const char* path, Answer& answer) {
    const File file(open(path, O_RDONLY | O_CLOEXEC));
    if (!file) throw Failure("cannot open the recorded stream");
    const std::string stream = read_all(file.get(), MAX_STREAM, "the recorded stream");
    constexpr size_t PACKET = 1400;
    for (size_t at = 0; at < stream.size() && !answer.complete(); at += PACKET) {
        answer.feed(std::string_view(stream).substr(at, PACKET));
    }
}

// ---- network ----------------------------------------------------------------

struct Transfer {
    CURL* curl;
    Answer& answer;
    std::string error_body;
    std::exception_ptr failure;  // An exception must not pass through curl, which is C.
};

size_t receive(char* bytes, size_t, size_t size, void* context) {
    auto& transfer = *static_cast<Transfer*>(context);
    try {
        long status = 0;
        curl_easy_getinfo(transfer.curl, CURLINFO_RESPONSE_CODE, &status);
        if (status != 200) {
            transfer.error_body.append(bytes, size);
            return transfer.error_body.size() <= MAX_ERROR_BODY ? size : CURL_WRITEFUNC_ERROR;
        }
        transfer.answer.feed({bytes, size});
        // Once the answer is complete, do not wait for the server to end the response.
        return transfer.answer.complete() ? CURL_WRITEFUNC_ERROR : size;
    } catch (...) {
        transfer.failure = std::current_exception();
        return CURL_WRITEFUNC_ERROR;
    }
}

template <typename Value>
void set(CURL* curl, CURLoption option, Value value) {
    if (curl_easy_setopt(curl, option, value) != CURLE_OK) throw Failure("this libcurl lacks something we need");
}

void record_connection(CURL* curl, double begun_ms, Timings& timings) {
    constexpr std::pair<const char*, CURLINFO> STEPS[] = {
        {"dns_ms", CURLINFO_NAMELOOKUP_TIME_T},
        {"connect_ms", CURLINFO_CONNECT_TIME_T},
        {"tls_ms", CURLINFO_APPCONNECT_TIME_T},
        {"first_byte_ms", CURLINFO_STARTTRANSFER_TIME_T},
    };
    for (const auto& [name, info] : STEPS) {
        curl_off_t us = 0;
        if (curl_easy_getinfo(curl, info, &us) == CURLE_OK && us > 0) timings.add(name, begun_ms + us / 1000.0);
    }
}

std::string any_certificate() {
    std::error_code error;
    for (const auto& entry : std::filesystem::directory_iterator(CA_FOLDER, error)) {
        if (entry.path().extension() == ".0" && entry.is_regular_file(error)) return entry.path();
    }
    return {};
}

[[noreturn]] void fail_http(long status, const std::string& body) {
    std::string message = "OpenAI answered HTTP " + std::to_string(status);
    // Only the code: the text of an authentication error quotes part of the key.
    const json reply = json::parse(body, nullptr, false);
    if (reply.is_object() && reply.contains("error") && reply["error"].is_object()) {
        const auto code = plain_word(reply["error"].value("code", json()));
        if (!code.empty()) message += ": " + code;
    }
    throw Failure(message);
}

void ask(const std::string& body, Answer& answer, Timings& timings) {
    const std::string authorization = "Authorization: Bearer " + load_key();
    timings.mark("key_ms");

    if (curl_global_init(CURL_GLOBAL_DEFAULT) != CURLE_OK) throw Failure("cannot start libcurl");
    // Never freed: the process ends right after this, and freeing it would delay the answer by 2 ms.
    CURL* curl = curl_easy_init();
    if (!curl) throw Failure("cannot start libcurl");

    curl_slist* list = nullptr;
    for (const char* header : {authorization.c_str(), "Content-Type: application/json", "Accept: text/event-stream",
                               "Expect:"}) {  // Never wait for permission to send the body.
        auto* appended = curl_slist_append(list, header);
        if (!appended) throw Failure("cannot prepare request headers");
        list = appended;
    }

    Transfer transfer{curl, answer, {}, {}};
    set(curl, CURLOPT_URL, API_URL);
    set(curl, CURLOPT_PROTOCOLS_STR, "https");
    set(curl, CURLOPT_PROXY, "");  // Also ignores the proxy variables in the environment.
    set(curl, CURLOPT_FOLLOWLOCATION, 0L);
    set(curl, CURLOPT_CAPATH, CA_FOLDER);
    // libcurl also parses the system's whole bundle, 8 ms of work, unless it is given another file.
    // One that is in the folder anyway makes nothing else trusted. Without one, the bundle is used.
    if (const auto file = any_certificate(); !file.empty()) set(curl, CURLOPT_CAINFO, file.c_str());
    set(curl, CURLOPT_HTTP_VERSION, static_cast<long>(CURL_HTTP_VERSION_1_1));  // One request: nothing to multiplex.
    set(curl, CURLOPT_NOSIGNAL, 1L);
    set(curl, CURLOPT_CONNECTTIMEOUT_MS, CONNECT_TIMEOUT_MS);
    set(curl, CURLOPT_TIMEOUT_MS, TIMEOUT_MS);
    set(curl, CURLOPT_HTTPHEADER, list);
    set(curl, CURLOPT_POSTFIELDSIZE_LARGE, static_cast<curl_off_t>(body.size()));
    set(curl, CURLOPT_POSTFIELDS, body.data());
    set(curl, CURLOPT_WRITEFUNCTION, receive);
    set(curl, CURLOPT_WRITEDATA, &transfer);
    timings.mark("setup_ms");

    const double begun_ms = timings.values["setup_ms"];
    const CURLcode result = curl_easy_perform(curl);
    record_connection(curl, begun_ms, timings);

    if (transfer.failure) std::rethrow_exception(transfer.failure);
    if (answer.complete()) return;
    long status = 0;
    curl_easy_getinfo(curl, CURLINFO_RESPONSE_CODE, &status);
    if (status != 0 && status != 200) fail_http(status, transfer.error_body);
    if (result != CURLE_OK) throw Failure(std::string("cannot reach OpenAI: ") + curl_easy_strerror(result));
}

// ---- program ----------------------------------------------------------------

std::string clean(const char* recording, Timings& timings) {
    const std::string input = read_all(STDIN_FILENO, MAX_TRANSCRIPT, "the transcript");
    timings.mark("stdin_ms");
    const auto transcript = strip(input);
    if (transcript.empty()) throw Failure("the transcript is empty");
    const std::string prompt = read_prompt();
    if (strip(prompt).empty()) throw Failure("the cleanup instructions are empty");
    const std::string body = make_request(prompt, transcript);
    timings.mark("request_ms");

    Answer answer(timings);
    if (recording) {
        replay(recording, answer);
    } else {
        ask(body, answer, timings);
    }
    if (!answer.complete()) throw Failure("the answer was cut off");
    const auto cleaned = unwrap(answer.text());
    if (cleaned.empty()) throw Failure("the answer is empty");
    if (cleaned.find(char(0)) != std::string_view::npos) throw Failure("the answer contains invalid text");
    return std::string(cleaned);
}

int run(const char* recording, Timings& timings) {
    std::string error;
    try {
        const std::string cleaned = clean(recording, timings);
        if (write_all(STDOUT_FILENO, cleaned)) return 0;
        error = "cannot write the answer";
    } catch (const Failure& failure) {
        error = failure.what();
    } catch (const json::exception&) {  // Its message can quote the text.
        error = "the transcript or the answer is malformed";
    } catch (const std::exception&) {
        error = "unexpected failure";
    }
    write_all(STDERR_FILENO, "cleanup: " + error + "\n");
    return 1;
}

double processor_ms() {
    timespec used{};
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &used);
    return used.tv_sec * 1e3 + used.tv_nsec / 1e6;
}

}  // namespace

int main(int argc, char** argv) {
    Timings timings;
    timings.add("loading_cpu_ms", processor_ms());  // Mostly the dynamic linker, before main.
    prctl(PR_SET_DUMPABLE, 0);                      // A crash must not leave the key in a core dump.
    unsetenv("SSLKEYLOGFILE");                      // libcurl would write the session's secrets there.

    const bool replaying = argc == 3 && std::string_view(argv[1]) == "--replay";
    if (argc != 1 && !replaying) {
        write_all(STDERR_FILENO, "usage: cleanup [--replay FILE] < transcript\n");
        return 2;
    }
    const int status = run(replaying ? argv[2] : nullptr, timings);
    if (const char* wanted = std::getenv("CLEANUP_TIMINGS"); wanted && std::string_view(wanted) == "1") {
        timings.mark("total_ms");
        write_all(STDERR_FILENO, timings.values.dump() + "\n");
    }
    _exit(status);  // Everything is written; skip taking the libraries down.
}
