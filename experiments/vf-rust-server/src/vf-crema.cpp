// Offline CREMA worker. Input is mono 44.1 kHz signed 16-bit PCM on stdin.
// No shell, external services or song paths. See CREMA.md for artifact pins.
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <iostream>
#include <stdexcept>
#include <vector>
#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#define ORT_API_MANUAL_INIT
#endif
#include <onnxruntime_cxx_api.h>

constexpr int Hop=4096, Classes=170, Hz=44100;
using Row=std::array<float,Classes>;
// Label order and transition prior from CREMA training/chords/resources/pump.pkl.
// Decode a complete path instead of taking the loudest label at each frame.
std::vector<int> decode(const std::vector<Row>& scores){
    const double change=std::log(0.957154635467057/0.00025352286705883413);
    std::array<double,Classes> path{};
    std::vector<std::array<uint8_t,Classes>> back(scores.size());
    for(size_t t=0;t<scores.size();++t){
        const int best=int(std::max_element(path.begin(),path.end())-path.begin());
        const double jump=path[best]-change;
        for(int j=0;j<Classes;j++){
            back[t][j]=uint8_t(path[j]>=jump?j:best);
            path[j]=std::max(path[j],jump)+std::log(std::max(scores[t][j],1e-12f));
        }
    }
    int j=int(std::max_element(path.begin(),path.end())-path.begin());
    std::vector<int> out(scores.size());
    for(size_t t=scores.size();t-->0;){out[t]=j;j=back[t][j];}
    return out;
}
int main() try {
#ifdef _WIN32
    _setmode(_fileno(stdin),_O_BINARY);
    auto dll=LoadLibraryExW(L"onnxruntime.dll",nullptr,LOAD_LIBRARY_SEARCH_APPLICATION_DIR|LOAD_LIBRARY_SEARCH_SYSTEM32);
    if(!dll)return 2;
    auto get=reinterpret_cast<decltype(&OrtGetApiBase)>(GetProcAddress(dll,"OrtGetApiBase"));
    if(!get)return 2;
    auto api=get()->GetApi(ORT_API_VERSION);if(!api)return 2;
    Ort::InitApi(api);
#endif
    Ort::Env env(ORT_LOGGING_LEVEL_ERROR,"VF");
    Ort::SessionOptions opts;opts.SetIntraOpNumThreads(3);opts.SetInterOpNumThreads(1);
    Ort::Session model(env,ORT_TSTR("crema_chords.onnx"),opts);
    auto mem=Ort::MemoryInfo::CreateCpu(OrtArenaAllocator,OrtMemTypeDefault);
    std::vector<int16_t> pcm;
    std::array<int16_t,16384> block{};
    while(auto n=fread(block.data(),sizeof(int16_t),block.size(),stdin)){
        if(pcm.size()+n>Hz*60*30)return 3;
        pcm.insert(pcm.end(),block.begin(),block.begin()+n);
    }
    if(ferror(stdin)||pcm.size()<Hop)return 4;
    const int frames=int(pcm.size()/Hop);
    std::vector<Row> scores(frames);
    // Exact frame-grid overlap, keeping context on both sides of each cut.
    constexpr int stride=384,context=42;
    for(int first=0;first<frames;first+=stride){
        int left=std::max(0,first-context), last=std::min(first+stride,frames);
        int right=std::min(frames,last+context);
        size_t stop=right==frames?pcm.size():right*Hop;
        size_t samples=stop-left*Hop;
        std::vector<float> audio(std::max<size_t>(samples,Hop*24),0.0f);
        for(size_t i=0;i<samples;++i)audio[i]=pcm[left*Hop+i]/32768.f;
        int64_t dims[]={1,int64_t(audio.size())};
        auto input=Ort::Value::CreateTensor<float>(mem,audio.data(),audio.size(),dims,2);
        const char* names[]={"audio"};const char* outputs[]={"chord_tag"};
        auto result=model.Run(Ort::RunOptions{nullptr},names,&input,1,outputs,1);
        auto shape=result[0].GetTensorTypeAndShapeInfo().GetShape();
        if(shape.size()!=2||shape[1]!=Classes||shape[0]<last-left)return 5;
        auto raw=result[0].GetTensorData<float>();
        for(int t=first;t<last;t++)std::copy_n(raw+(t-left)*Classes,Classes,scores[t].begin());
    }
    auto path=decode(scores);
    const char* roots[]={"Bb","A","B","Db","C","Eb","D","E","F#","F","Ab","G"};
    const char* types[]={"7","aug","dim","dim7","m7b5","","6","maj7","m","m6","m7","mMaj7","sus2","sus4"};
    bool comma=false;std::cout<<"[";
    for(int i=0,j;i<frames;i=j){
        int tag=path[i];j=i+1;while(j<frames&&path[j]==tag)++j;
        if(tag>=168)continue;
        float prob=0;for(int t=i;t<j;t++)prob+=scores[t][tag];
        prob/=j-i;
        if(!std::isfinite(prob)||prob<0.24f||j-i<2)continue;
        if(comma)std::cout<<",";comma=true;
        std::cout<<"{\"start\":"<<double(i*Hop)/Hz<<",\"end\":"<<(j==frames?double(pcm.size()):double(j*Hop))/Hz
          <<",\"label\":\""<<roots[tag/14]<<types[tag%14]<<"\",\"confidence\":"<<prob<<",\"reviewed\":false}";
    }
    std::cout<<"]";return 0;
} catch(const std::exception& e){std::cerr<<e.what();return 1;}
