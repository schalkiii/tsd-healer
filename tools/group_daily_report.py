import json

with open('D:/workspace/tsd-healer/daily_report.json', 'r', encoding='utf-8') as f:
    d = json.load(f)

WB_PREFIX = 'C:\\Users\\qi.shao\\.workbuddy\\'
WS_PREFIX = 'D:\\workspace\\'

groups = {}
for item in d['findings']:
    if item.get('verdict') != 'confirmed-cipher':
        continue
    p = item['path']
    if p.startswith(WB_PREFIX):
        rest = p[len(WB_PREFIX):]
        parts = rest.split('\\')
        top = parts[0]
        if top == 'workspace':
            key = '.workbuddy/workspace(sessions)'
        elif top == 'logs' and len(parts) > 1:
            key = '.workbuddy/logs/' + parts[1]
        else:
            key = '.workbuddy/' + top
    elif p.startswith(WS_PREFIX):
        key = 'workspace/' + p[len(WS_PREFIX):].split('\\')[0]
    else:
        key = p
    groups[key] = groups.get(key, 0) + 1

for k, v in sorted(groups.items(), key=lambda x: -x[1]):
    print(f'{v:>5}  {k}')
