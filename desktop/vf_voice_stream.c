/* SPDX-License-Identifier: GPL-3.0-only
 * Private child of the local Studio server. No audio device, file or listener.
 * Frames arrive as little-endian 16 kHz mono samples via an inherited socket.
 */
#include "vf_core.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void *(*model_new)(const char *);
static void *(*new_grammar)(void *,float,const char *);
static int (*accept)(void *,const char *,int);
static const char *(*partial)(void *);
static const char *(*result)(void *);
static void (*log_level)(int);
static void (*release_model)(void *);
static void (*release_rec)(void *);
#define SYM(name, key) do { *(void **)(&name)=dlsym(lib,"vosk_" key); if(!name)return 3; } while(0)

static int packet(char *data, size_t max) {
    uint32_t length;
    if(fread(&length,1,4,stdin)!=4 || length==0 || length>=max)return 0;
    if(fread(data,1,length,stdin)!=length)return 0;
    data[length]=0;
    return (int)length;
}

static int report(const vf_engine *e, uint64_t samples) {
    const vf_word_ref *w=&e->words[e->current_word];
    printf("{\"lineIndex\":%u,\"wordIndex\":%u,\"wordInLine\":%u,\"confidence\":%.3f,\"audioMs\":%llu}\n",
           (unsigned)w->line,(unsigned)e->current_word,(unsigned)w->word_in_line,
           e->confidence,(unsigned long long)(samples/16));
    return fflush(stdout);
}

static char previous[4096],pending_text[4096];

/* Vosk returns a single text or partial field when word alternatives are off.
 * The grammar admits only normalized words. Do not retain or log hypotheses. */
static void follow(vf_engine *e, const char *json, int final, uint64_t samples, uint64_t *pending) {
    const char *key=final?"\"text\"":"\"partial\"";
    const char *p=json?strstr(json,key):NULL;
    if(!p || !(p=strchr(p+strlen(key),':')) || !(p=strchr(p,'"')))return;
    const char *end=strchr(++p,'"');
    if(!end || end==p || end-p>=4096){return;}
    char heard[4096];
    memcpy(heard,p,(size_t)(end-p));
    heard[end-p]=0;
    if(!final && !strcmp(previous,heard))return;
    int at_end=0;
    vf_engine_follow_transcript_policy(e,heard,strlen(heard),final,0,&at_end);
    strcpy(previous,heard);
    if(!at_end)*pending=0;
    /* Hold the last sung word briefly. A later confirmed match wins over
       the rollover. Count audio samples, never network or UI timer ticks. */
    if(at_end){
        if(!*pending)*pending=samples+3200; /* Windows default, 200 ms at 16 kHz. */
        strcpy(pending_text,heard);
    }
}

int main(int argc,char **argv) {
    if(argc!=3)return 2;
    void *lib=dlopen(argv[1],RTLD_NOW|RTLD_LOCAL);
    if(!lib)return 3;
    SYM(model_new,"model_new");
    SYM(new_grammar,"recognizer_new_grm");
    SYM(accept,"recognizer_accept_waveform");
    SYM(result,"recognizer_result");
    SYM(partial,"recognizer_partial_result");
    SYM(log_level,"set_log_level");
    SYM(release_rec,"recognizer_free");
    SYM(release_model,"model_free");
    log_level(-1);
    static vf_engine engine;
    static char text[VF_MAX_TEXT_BYTES],grammar[131072],audio[8193];
    int length=packet(text,sizeof(text));
    if(!length || !packet(grammar,sizeof(grammar)))return 4;
    vf_engine_init(&engine);
    if(vf_engine_load_text(&engine,text,(size_t)length)!=0 || !engine.word_count)return 4;
    uint32_t line;
    if(fread(&line,1,sizeof(line),stdin)!=sizeof(line)||line>=engine.line_count)return 4;
    engine.current_word=engine.lines[line].first_word;
    if(vf_engine_command(&engine,VF_COMMAND_START)!=0)return 4;
    void *model=model_new(argv[2]);
    if(!model)return 5;
    void *rec=new_grammar(model,16000.f,grammar);
    if(!rec)return 6;
    uint64_t samples=0,pending=0;
    if(report(&engine,0)!=0)return 7;
    while((length=packet(audio,sizeof(audio)))>0) {
        if(length%2!=0)break;
        samples+=(unsigned)length/2;
        int final=accept(rec,audio,length);
        if(final<0)return 8;
        follow(&engine,final?result(rec):partial(rec),final,samples,&pending);
        if(pending && samples>=pending) {
            vf_engine_follow_transcript_policy(&engine,pending_text,strlen(pending_text),0,1,NULL);
            pending=0;
        }
        if(final)previous[0]=0;
        if(report(&engine,samples)!=0)break;
    }
    release_rec(rec);
    release_model(model);
    return 0;
}
