#include "shared_frames.hpp"
#include <cstring>

namespace poke {
SharedFrames::SharedFrames(const Frame& frame) {
    capacity_=uint32_t(frame.bgr.total()*3); slots_=std::max<uint32_t>(2,std::min<uint32_t>(8,128*1024*1024/capacity_));
    mapping_name_="Local\\AutoPokeFrames-"+frame.session; mutex_name_=mapping_name_+"-mutex";
    mutex_.reset(CreateMutexW(nullptr,FALSE,wide(mutex_name_).c_str()));
    size_t size=64+size_t(slots_)*(32+capacity_);
    mapping_.reset(CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,DWORD(size),wide(mapping_name_).c_str()));
    if (!mapping_.get() || !mutex_.get()) throw Error("SHARED_MEMORY", "Cannot create frame mapping");
    bytes_=static_cast<unsigned char*>(MapViewOfFile(mapping_.get(),FILE_MAP_ALL_ACCESS,0,0,size));
    if (!bytes_) throw Error("SHARED_MEMORY", "Cannot map frames");
    SharedHeader header{}; std::memcpy(header.magic,"PKFRAME1",8);
    header.version=1; header.header_size=64; header.slot_count=slots_; header.payload_capacity=capacity_;
    header.width=frame.bgr.cols; header.height=frame.bgr.rows; header.stride=frame.bgr.cols*3; header.state=1;
    std::memcpy(bytes_,&header,64);
}
SharedFrames::~SharedFrames() {
    if (bytes_) {
        auto result=WaitForSingleObject(mutex_.get(),0);
        if (result==WAIT_OBJECT_0 || result==WAIT_ABANDONED) {
            reinterpret_cast<SharedHeader*>(bytes_)->state=0; ReleaseMutex(mutex_.get());
        }
        UnmapViewOfFile(bytes_);
    }
}
void SharedFrames::publish(const Frame& frame) {
    if (frame.bgr.total()*3!=capacity_) throw Error("FRAME_FORMAT", "Capture geometry changed; reconnect video source");
    auto result=WaitForSingleObject(mutex_.get(),0);
    if (result!=WAIT_OBJECT_0 && result!=WAIT_ABANDONED) return;
    auto data=bytes_+64+((frame.sequence-1)%slots_)*(32+capacity_);
    SlotHeader slot{frame.sequence,frame.timestamp_ns,capacity_,uint32_t(frame.bgr.cols),uint32_t(frame.bgr.rows),uint32_t(frame.bgr.cols*3)};
    std::memcpy(data+32,frame.bgr.data,capacity_); std::memcpy(data,&slot,32);
    auto header=reinterpret_cast<SharedHeader*>(bytes_);
    header->latest_sequence=frame.sequence; header->timestamp_ns=frame.timestamp_ns;
    ReleaseMutex(mutex_.get());
}
Json SharedFrames::descriptor() const { return {{"version",1},{"mapping",mapping_name_},{"mutex",mutex_name_},{"slots",slots_},{"capacity",capacity_},{"format","BGR24"},{"clock","qpc_ns"}}; }
SharedFrameReader::SharedFrameReader(const Json& descriptor) {
    if(descriptor.value("version",0)!=1)throw Error("FRAME_PROTOCOL","Unsupported frame protocol");
    const auto slots=descriptor.at("slots").get<int64_t>(),capacity=descriptor.at("capacity").get<int64_t>();
    if(slots<2||slots>8||capacity<1||capacity>3840*2160*3)throw Error("FRAME_PROTOCOL","Invalid mapping bounds");
    slots_=uint32_t(slots);capacity_=uint32_t(capacity);
    mapping_.reset(OpenFileMappingW(FILE_MAP_READ,FALSE,wide(descriptor.at("mapping")).c_str()));
    mutex_.reset(OpenMutexW(SYNCHRONIZE|MUTEX_MODIFY_STATE,FALSE,wide(descriptor.at("mutex")).c_str()));
    if(!mapping_.get()||!mutex_.get())throw SharedFrameSystemError(GetLastError(),"Cannot open frame mapping");
    bytes_=static_cast<const unsigned char*>(MapViewOfFile(mapping_.get(),FILE_MAP_READ,0,0,64+size_t(slots_)*(32+capacity_)));
    if(!bytes_)throw SharedFrameSystemError(GetLastError(),"Cannot map frames");
}
SharedFrameReader::~SharedFrameReader(){if(bytes_)UnmapViewOfFile(bytes_);}
FrameRead SharedFrameReader::read(bool next_frame,int max_age_ms) {
    const auto result=WaitForSingleObject(mutex_.get(),2);if(result==WAIT_TIMEOUT)return {};
    if(result!=WAIT_OBJECT_0&&result!=WAIT_ABANDONED)throw SharedFrameSystemError(GetLastError(),"Cannot lock frame mapping");
    struct Unlock {HANDLE handle;~Unlock(){ReleaseMutex(handle);}} unlock{mutex_.get()};
    if(result==WAIT_ABANDONED)throw Error("FRAME_STOPPED","Frame writer exited during publication");
    SharedHeader header;std::memcpy(&header,bytes_,sizeof(header));
    if(std::memcmp(header.magic,"PKFRAME1",8)||header.version!=1||header.header_size!=64||header.slot_count!=slots_||header.payload_capacity!=capacity_)
        throw Error("FRAME_FORMAT","Invalid frame mapping");
    const auto now=now_ns(),age=uint64_t(std::max(0,max_age_ms))*1000000;
    const auto stale=[&](uint64_t timestamp){return now>timestamp&&now-timestamp>age;};
    if(header.state!=1||stale(header.timestamp_ns))throw Error("FRAME_STOPPED","Video source stopped or frame is stale");
    SlotHeader selected{};const unsigned char* pixels=nullptr;
    for(uint32_t index=0;index<slots_;++index) {
        const auto address=bytes_+64+size_t(index)*(32+capacity_);SlotHeader slot;std::memcpy(&slot,address,sizeof(slot));
        if(slot.sequence<=cursor_||slot.sequence>header.latest_sequence||stale(slot.timestamp_ns))continue;
        if(!pixels||(next_frame?slot.sequence<selected.sequence:slot.sequence>selected.sequence)){selected=slot;pixels=address+32;}
    }
    if(!pixels)return {};
    const auto& s=selected;
    if(s.payload_size!=capacity_||!s.stride||s.stride>capacity_||uint64_t(s.width)*3!=s.stride||uint64_t(s.stride)*s.height!=capacity_)
        throw Error("FRAME_FORMAT","Invalid frame layout");
    const auto skipped=cursor_?s.sequence-cursor_-1:0;cursor_=s.sequence;
    if(cached_&&cached_->sequence==s.sequence&&cached_->timestamp_ns==s.timestamp_ns&&
       cached_->bgr.cols==int(s.width)&&cached_->bgr.rows==int(s.height))return {cached_,skipped};
    auto frame=std::make_shared<Frame>();frame->sequence=s.sequence;frame->timestamp_ns=s.timestamp_ns;
    frame->bgr=cv::Mat(int(s.height),int(s.width),CV_8UC3,const_cast<unsigned char*>(pixels),s.stride).clone();
    cached_=frame;return {std::move(frame),skipped};
}
}
