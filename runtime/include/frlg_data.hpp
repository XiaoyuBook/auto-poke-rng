#pragma once
#include "common.hpp"
#include <filesystem>
#include <map>
#include <vector>
namespace poke::frlg {
struct SeedEntry {std::string key, button;int time;uint32_t seed;};
struct SeedTable {
    uint32_t count=0;
    std::map<uint32_t,std::vector<SeedEntry>> by_seed;
    std::map<std::string,std::vector<SeedEntry>> by_key;
};
class Data {
    std::filesystem::path root_;
    std::map<std::string,SeedTable> seeds_;
public:
    Json values;
    Data();
    const SeedTable& seeds(const std::string& game);
    void clear_cache() {seeds_.clear();}
    std::string path() const {return utf8(root_.wstring());}
    int species_id(const std::string&) const;
    std::string species_name(int) const;
    std::string ability_name(int) const;
    Json personal(int) const;
};
Data& data();
std::string hex(uint32_t,int digits);
Json settings(int);
Json mode_of(const Json&);
Json initial_routes(const std::string&,uint32_t,int count,int64_t offset,const Json& mode);
Json exact_seed(const std::string&,uint32_t,const Json& mode);
Json route_result(const std::string&,uint32_t,uint64_t,int,const Json&);
}
