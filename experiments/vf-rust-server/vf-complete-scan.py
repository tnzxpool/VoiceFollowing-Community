"""Choose a recurrent instrument in Other. Never classify two players by stereo side."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import numpy as np

MODEL_HASH = '4d8b4a53282dc83ef04e3e7dbc4fbc98082e34e44ed798e16c3a0cdd4c584faf'
STEP = .48
# Index in the pinned AudioSet classifier, specialist, parent if available.
ROLES = [(203,'harmonica',None),(204,'accordion',None),(150,'organ',None),
         (153,'synth',None),(186,'violin',184),(188,'cello',184),(189,'doublebass',184),
         (181,'frenchhorn',180),(182,'trumpet',180),(183,'trombone',180),
         (191,'flute',190),(192,'saxophone',190),(193,'clarinet',190),
         (169,'tambourine',156),(164,'timpani',156),(148,'piano',147),
         (184,'strings',None),(185,'strings',None),(180,'brass',None),
         (190,'woodwind',None),(156,'percussion',None)]

def pick(matrix, duration):
    ranking = []
    for index, role, parent in ROLES:
        # The available specialist isolates the entire organ family.
        scores = matrix[:,150:153].max(axis=1) if role=='organ' else matrix[:,index]
        hits = scores >= .075
        count = int(hits.sum())
        # A harmonica, accordion, organ or slide guitar can sound like reeds
        # or bowed strings in a residual. Suppress conflicting local evidence
        # even when the strongest source has no installed specialist.
        if index in (180,181,182,183,184,185,186,188,189,190,191,192,193):
            rival=matrix[:,[139,150,151,152,203,204,205]].max(axis=1)
            competing=np.convolve((rival>.30)&(rival>scores),np.ones(5),'same')>0
            if np.count_nonzero(hits & competing) >= .35*max(count,1):
                continue
            scores=np.where(competing,0,scores)
            hits=scores >= .075
            count=int(hits.sum())
        regions = sum(int(hits[i:i+42].sum())>=2 for i in range(0,len(scores),42))
        # Isolated peaks (including many labels for the same short sound) are not enough.
        if regions < 3 or count < 10 or scores.max() < .15:
            continue
        # A family alone is less specific than a supported child class.
        if parent is None and (regions < 4 or scores.max() < .35):
            continue
        if parent is not None and (hits & (matrix[:,parent] >= .035)).sum() < count*.35:
            continue
        start = int(np.argmax(np.convolve(scores,np.ones(12),'valid'))) * STEP
        strength = (regions,min(count,regions*6),float(scores.mean()))
        ranking.append((strength,index,parent,dict(sourceRole='other',targetRole=role,
                        modelId='studio-'+role,score=round(float(scores.max()),5),
                        startSec=round(start,3),endSec=round(min(duration,start+5.76),3))))
    # One specialist per scan, preferring a precise instrument over its family.
    parents = {item[2] for item in ranking if item[2] is not None}
    ranked = [e for e in ranking if e[1] not in parents]
    return [max(ranked,key=lambda e:e[0])[3]] if ranked else []

def detect(path):
    import soundfile as sf
    from scipy.signal import resample_poly
    from mediapipe.tasks.python import audio
    from mediapipe.tasks.python.components import containers
    from mediapipe.tasks.python.core.base_options import BaseOptions
    model = Path(os.environ['VF_SCAN_YAMNET']).read_bytes()
    if hashlib.sha256(model).hexdigest()!=MODEL_HASH:
        raise ValueError('Classifier checksum mismatch')
    scores = []
    opts=audio.AudioClassifierOptions(base_options=BaseOptions(model_asset_buffer=model),
                                     score_threshold=0.0,max_results=521)
    with sf.SoundFile(path) as src, audio.AudioClassifier.create_from_options(opts) as session:
        rate = src.samplerate
        duration = len(src)/rate
        gcd = math.gcd(rate,16000)
        # Bound working memory. Synchronize chunks to 50 classifier hops, including lookahead.
        for start in range(0,len(src),24*rate):
            src.seek(start)
            mono = src.read(25*rate,always_2d=True,dtype='float32').mean(1)
            wave = np.pad(resample_poly(mono,16000//gcd,rate//gcd),(0,15600))
            for n in range(0,min(24*16000,math.ceil(len(mono)*16000/rate)),7680):
                block = containers.AudioData.create_from_array(wave[n:n+15600],sample_rate=16000)
                row = np.zeros(521,dtype='float32')
                for c in session.classify(block)[0].classifications[0].categories:
                    row[c.index]=c.score
                scores.append(row)
    return pick(np.asarray(scores),duration) if scores else []

if __name__=='__main__':
    args=argparse.ArgumentParser()
    args.add_argument('--mix',required=True)
    args.add_argument('--other')
    opt=args.parse_args()
    print(json.dumps({'candidates':detect(opt.other) if opt.other else []},allow_nan=False))
