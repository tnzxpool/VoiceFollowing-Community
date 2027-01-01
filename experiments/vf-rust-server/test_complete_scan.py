"""Run with python -B test_complete_scan.py. No weights or recordings required."""
import runpy
import unittest
from pathlib import Path
import numpy as np

pick=runpy.run_path(str(Path(__file__).with_name('vf-complete-scan.py')))['pick']

class TestChoice(unittest.TestCase):
    def setUp(self):
        self.x=np.zeros((480,521),dtype='float32')

    def test_silence_and_short_burst(self):
        self.assertEqual(pick(self.x,231),[])
        self.x[121:138,180:184]=.96
        self.assertEqual(pick(self.x,231),[])

    def test_not_two_guitarists(self):
        self.x[:,135:139]=.98
        self.assertEqual(pick(self.x,231),[])

    def test_one_sustained_candidate_over_strong_single_burst(self):
        self.x[2:17,180:184]=.97
        for offset in range(84,340,50):
            self.x[offset:offset+5,186]=.16
            self.x[offset:offset+5,184]=.28
        self.x[284:289,186]=.52
        chosen,=pick(self.x,231)
        self.assertEqual(chosen['sourceRole'],'other')
        self.assertEqual(chosen['modelId'],'studio-violin')
        self.assertTrue(chosen['startSec']<=284*.48<=chosen['endSec'])
        self.x[:,184]=0
        self.assertEqual(pick(self.x,231),[])

    def test_simultaneous_harmonica_vetoes_misleading_bowed_strings(self):
        self.x[5:235:3,184:187]=.42
        self.x[6:235:3,203]=.91
        self.assertEqual(pick(self.x,231)[0]['targetRole'],'harmonica')
        # A separate section with harmonica should not suppress real strings.
        self.x[:,203]=0
        self.x[300:410,203]=.91
        self.assertEqual(pick(self.x,231)[0]['targetRole'],'violin')

    def test_unspecific_wind(self):
        self.x[50:380:5,190]=.20
        self.assertEqual(pick(self.x,231),[])
        self.x[50:380:5,190]=.55
        chosen,=pick(self.x,231)
        self.assertEqual(chosen['targetRole'],'woodwind')

    def test_hammond_is_not_an_independent_specialist(self):
        for index,expected in [(150,'organ'),(151,'organ'),(152,'organ'),(153,'synth'),(204,'accordion')]:
            self.x.fill(0)
            self.x[5:335:3,index]=.62
            chosen,=pick(self.x,231)
            self.assertEqual(chosen['modelId'],'studio-'+expected)

    def test_alternative_instrument(self):
        self.x[50:380:5,190:193]=.62
        self.x[:,191]=0
        chosen,=pick(self.x,231)
        self.assertEqual(chosen['targetRole'],'saxophone')

if __name__=='__main__':
    unittest.main()
