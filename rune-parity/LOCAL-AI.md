# Optional local AI (ears + sight)

Dewpoint's optional local AI adds speech transcription (ears) and screen-aware
vision (sight) using on-demand runtimes and models. It is not part of the release
package and is off by default.

Install location: %LOCALAPPDATA%\Dewpoint\ai (override with DEWPOINT_AI_DIR).

Commands (dewpoint-ai-cli):
- status [--json]   Show install state, components and sizes.
- install           Download and SHA-256 verify all components.
- uninstall         Remove downloaded models and runtimes.
- enable | disable  Persist the AI voice toggle in config.json.

Components: Whisper speech runtime + tiny.en model (ears); llama.cpp vision
runtime + SmolVLM-256M model and projector (sight). Total download is about 360 MB.

Status values: not-installed, partial, installed. Each component reports ok/missing
with size details. AI is optional and not required for normal device control.
