const fs = require('fs');
const path = 'rust/crates/sh3d-app/src/main.rs';
let s = fs.readFileSync(path, 'utf8');
const before = 'if plan_only { self.invalidate_plan_only(); }\n            else { self.refresh_scene_assets(); self.invalidate_plan_assets(); }';
const after = 'if plan_only { self.invalidate_plan_only(); }\n            else if label_edit { self.invalidate_label_scene(); }\n            else { self.refresh_scene_assets(); self.invalidate_plan_assets(); }';
const normalized = s.replaceAll('\r\n', '\n');
if (normalized.split(before).length !== 3) throw Error('Expected undo and redo branches');
fs.writeFileSync(path, normalized.replaceAll(before, after));
