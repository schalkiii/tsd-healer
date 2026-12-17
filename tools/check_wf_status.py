import json
import subprocess

with open('daily_report.json', 'r', encoding='utf-8') as f:
    report = json.load(f)

wf = [f_['path'] for f_ in report.get('findings', [])
      if f_.get('verdict') == 'confirmed-cipher' and 'waveform-debug' in f_['path']]

r = subprocess.run(['git', '-C', 'D:/workspace/waveform-debug', 'ls-files'],
                   capture_output=True, text=True)
tracked = set(r.stdout.strip().split('\n'))

BS = chr(92)  # backslash
prefix = 'D:/workspace/waveform-debug/'
tracked_cnt = 0
untracked = []
for p in wf:
    rel = p.replace(BS, '/').split(prefix, 1)[1]
    if rel in tracked:
        tracked_cnt += 1
    else:
        untracked.append(rel)

print(f'tracked: {tracked_cnt}, untracked: {len(untracked)}')
for u in untracked:
    print('UNTRACKED:', u)
