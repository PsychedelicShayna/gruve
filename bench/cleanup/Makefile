# Uses only the system's libcurl, libcrypto and nlohmann/json headers. Installs nothing.
BIN      ?= 10-cleanup
CXXFLAGS ?= -O2 -Wall -Wextra -Wpedantic -Wshadow -D_FORTIFY_SOURCE=3 -fstack-protector-strong
LDFLAGS  ?= -Wl,-O1,--as-needed,-z,relro,-z,now

$(BIN): main.cpp Makefile
	$(CXX) -std=c++23 $(CPPFLAGS) $(CXXFLAGS) $< -o $@ $(LDFLAGS) -lcurl -lcrypto

# Set BIN to a path outside the checkout for a one-off comparison.
