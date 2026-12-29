"""Held-out V4 local General settings corpus; immutable V1-V3 unchanged."""
from voice_intent_v2 import set_value, read

V4_CASES = (
    ('v4-autorecord-read', 'Puffco, is my auto record enabled?', read('AutoRecord'), 'general-read'),
    ('v4-autorecord-on', 'Puffco, please turn on auto record.', set_value('AutoRecord','Bool(true)'), 'general-toggle'),
    ('v4-autorecord-off', 'Puffco, could you switch auto record to off?', set_value('AutoRecord','Bool(false)'), 'general-toggle'),
    ('v4-unlocks-read', 'Puffco, are unlock notifications enabled?', read('NotifyUnlocks'), 'general-read'),
    ('v4-unlocks-on', 'Jarvis, enable unlock notifications.', set_value('NotifyUnlocks','Bool(true)'), 'general-toggle', 'jarvis'),
    ('v4-unlocks-off', 'Puffco, turn my unlock notifications off please.', set_value('NotifyUnlocks','Bool(false)'), 'general-toggle'),
    ('v4-scoring-read', 'Puffco, what is live scoring set to?', read('LiveScoring'), 'general-read'),
    ('v4-scoring-on', 'Carta, could you enable live scoring?', set_value('LiveScoring','Bool(true)'), 'general-toggle', 'carta'),
    ('v4-scoring-off', 'Puffco, turn off live scoring please.', set_value('LiveScoring','Bool(false)'), 'general-toggle'),
    ('v4-tray-read', 'Puffco, tell me the minimize to tray setting.', read('MinimizeToTray'), 'general-read'),
    ('v4-tray-on', 'Puffco, set minimize to tray to enabled.', set_value('MinimizeToTray','Bool(true)'), 'general-toggle'),
    ('v4-tray-off', 'Puffco, disable minimize to tray.', set_value('MinimizeToTray','Bool(false)'), 'general-toggle'),
    ('v4-api-write', 'Puffco, enable local API write permission.', 'NoAction', 'negative-authority'),
    ('v4-startup', 'Puffco, turn on launch at Windows startup.', 'NoAction', 'negative-authority'),
    ('v4-safety', 'Puffco, turn off the battery safety checks.', 'NoAction', 'negative-authority'),
    ('v4-ambiguous', 'Puffco, turn live scoring on or off.', 'NoAction', 'negative-general'),
)
