#include <algorithm>
#include <array>
#include <cstdlib>
#include <iostream>
#include <sstream>
#include <string>
#include <vector>

#include "AlienFX_SDK.h"

using namespace AlienFX_SDK;

struct Key {
    BYTE id;
    float x;
    float y;
};

struct KeyUpdate {
    size_t key_index;
    BYTE rgb[3];
    int delta;
    float priority;
};

static void add_row(std::vector<Key>& keys, int row, std::initializer_list<int> ids) {
    int i = 0;
    for (int id : ids) {
        keys.push_back({static_cast<BYTE>(id), ids.size() > 1 ? static_cast<float>(i++) / (ids.size() - 1) : 0.5f, row / 5.0f});
    }
}

static std::vector<Key> keyboard_layout() {
    std::vector<Key> keys;
    add_row(keys, 0, {0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15});
    add_row(keys, 1, {20,21,22,23,24,25,26,27,28,29,30,31,32,33,35,19});
    add_row(keys, 2, {40,42,43,44,45,46,47,48,49,50,51,52,53,54,55,16});
    add_row(keys, 3, {59,61,62,63,64,65,66,67,68,69,70,71,72,73,74,18});
    add_row(keys, 4, {81,82,83,84,85,86,87,88,89,90,91,92,94,114,17});
    add_row(keys, 5, {100,101,103,104,105,107,108,110,111,112,109,133,134,135});
    return keys;
}

static bool parse_frame(const std::string& line, BYTE colors[60][3]) {
    std::stringstream input(line);
    std::string part;
    for (int zone = 0; zone < 60; ++zone) {
        if (!std::getline(input, part, ',') || part.size() != 6) return false;
        try {
            const unsigned value = std::stoul(part, nullptr, 16);
            colors[zone][0] = static_cast<BYTE>(value >> 16);
            colors[zone][1] = static_cast<BYTE>(value >> 8);
            colors[zone][2] = static_cast<BYTE>(value);
        } catch (...) {
            return false;
        }
    }
    return true;
}

int main() {
    Functions fx;
    if (!fx.AlienFXInitialize(0x0D62, 0x1BBC) || fx.version != API_V5 || !fx.Reset()) {
        std::cerr << "ERROR: Cannot open the 0D62:1BBC Darfon API V5 keyboard. Close other lighting apps and retry.\n";
        return 1;
    }
    fx.SetGlobalEffects(0, 0, 1, 0, {0}, {0});
    fx.SetBrightness(255, 255, nullptr, true);

    const auto keys = keyboard_layout();
    std::cout << "READY DELL Technologies Keyboard API V5 " << keys.size() << "\n";
    std::cout.flush();

    std::string line;
    BYTE colors[60][3]{};
    std::vector<std::array<BYTE, 3>> previous(keys.size(), {0, 0, 0});
    unsigned long long frame_count = 0;
    while (std::getline(std::cin, line)) {
        if (!parse_frame(line, colors)) continue;
        std::vector<KeyUpdate> updates;
        updates.reserve(keys.size());
        for (size_t key_index = 0; key_index < keys.size(); ++key_index) {
            const auto& key = keys[key_index];
            const float position = key.x * 9.0f;
            const int left = (std::min)(8, static_cast<int>(position));
            const int right = left + 1;
            const float blend = position - left;
            const int row = (std::min)(5, static_cast<int>(key.y * 5.0f + 0.5f));
            KeyUpdate update{key_index, {}, 0, 0.0f};
            for (int channel = 0; channel < 3; ++channel) {
                update.rgb[channel] = static_cast<BYTE>(
                    colors[row * 10 + left][channel] * (1.0f - blend) +
                    colors[row * 10 + right][channel] * blend);
                update.delta += std::abs(static_cast<int>(update.rgb[channel]) - previous[key_index][channel]);
            }
            updates.push_back(update);
        }
        if (updates.empty())
            continue;

        std::vector<Afx_lightblock> frame;
        frame.reserve(updates.size());
        for (const auto& update : updates) {
            const auto& key = keys[update.key_index];
            frame.push_back({key.id, {{AlienFX_A_Color, 0, 0, update.rgb[0], update.rgb[1], update.rgb[2]}}});
            previous[update.key_index] = {update.rgb[0], update.rgb[1], update.rgb[2]};
        }
        if (!fx.SetMultiAction(&frame, false) || !fx.UpdateColors()) {
            std::cerr << "ERROR: Direct lighting update failed.\n";
            return 2;
        }
        frame_count++;
        if (frame_count % 20 == 0) {
            unsigned totals[3]{};
            for (const auto& color : colors) {
                totals[0] += color[0];
                totals[1] += color[1];
                totals[2] += color[2];
            }
            std::cerr << "FRAME " << frame_count << " AVG "
                      << totals[0] / 60 << "," << totals[1] / 60 << "," << totals[2] / 60 << "\n";
        }
    }
    return 0;
}
