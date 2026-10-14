#pragma once
#include "ecs_value.hpp"

namespace poke::automation {
inline constexpr auto advance_parameter = "_目标帧数";
inline constexpr auto hit_parameter = "_闪帧";
inline constexpr auto teleport_parameter = "_瞬移精灵槽位";
bool starter_species(const Json& species);
bool roamer_species(const Json& species);
Json script_parameters(const std::string& text);
std::string apply_script_parameters(const std::string& text, const Json& values);
std::string replace_script_parameter(const std::string& text, const std::string& name, const ecs::Integer& value);
std::string prepare_teleport_script(const std::string& text, const ecs::Integer& slot, const Json& species);
Json optional_script_integer(const Json& script, const std::string& name);
ecs::Integer advance_script_offset(const std::string& text);
std::string zero_underground_advance(const std::string& text);
void validate_static_scripts(const Json& scripts, const Json& options);
}
