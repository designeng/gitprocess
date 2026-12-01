import { useEffect, useState } from 'react'
import { api } from '../api'
import { MODEL_ALIASES, type Repo } from '../types'

interface Props {
  repo: Repo
  onClose: () => void
}

/**
 * Settings of one repository, kept in the app's data dir (never in the
 * repository). Empty fields fall back to the app-wide defaults.
 */
export default function RepoSettings({ repo, onClose }: Props) {
  const [checklist, setChecklist] = useState('')
  const [defaultChecklist, setDefaultChecklist] = useState('')
  const [prompt, setPrompt] = useState('')
  const [model, setModel] = useState('')
  const [tools, setTools] = useState('')
  const [loaded, setLoaded] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    api.repoConfig(repo.id).then(
      (c) => {
        setChecklist(c.checklist ?? '')
        setDefaultChecklist(c.default_checklist)
        setPrompt(c.prompt)
        setModel(c.settings.model ?? '')
        setTools((c.settings.allowed_tools ?? []).join('\n'))
        setLoaded(true)
      },
      (e) => setError(String(e)),
    )
  }, [repo.id])

  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', k)
    return () => window.removeEventListener('keydown', k)
  }, [onClose])

  const save = async () => {
    setSaving(true)
    setError(null)
    try {
      await api.saveRepoConfig(repo.id, {
        checklist: checklist.trim() ? checklist : null,
        prompt,
        settings: { model: model.trim() || null, allowed_tools: tools.split('\n').map((t) => t.trim()).filter(Boolean) },
      })
      onClose()
    } catch (e) {
      setError(String(e))
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="modal" onClick={onClose}>
      <div className="modal-body settings" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <b>{repo.title}</b>
          <span className="muted">settings · empty fields use the app defaults</span>
          <button className="x" onClick={onClose} title="Close">
            ×
          </button>
        </div>
        {error && <div className="banner error">{error}</div>}
        {loaded && (
          <div className="settings-form">
            <label>
              Model
              <select value={model} onChange={(e) => setModel(e.target.value)}>
                <option value="">default (GITPROCESS_MODEL or claude's own)</option>
                {MODEL_ALIASES.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
              <span className="hint">A model chosen in a workspace's chat wins over this.</span>
            </label>
            <label>
              Instructions for the agent
              <textarea
                rows={5}
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                placeholder="Added to the system prompt of every workspace of this repository, e.g. conventions to check."
              />
            </label>
            <label>
              Extra allowed tools, one rule per line
              <textarea
                rows={3}
                value={tools}
                onChange={(e) => setTools(e.target.value)}
                placeholder={'Bash(cargo test:*)\nBash(npm test:*)'}
              />
              <span className="hint">
                Pull requests and branches may contain other people's code: a rule like <code>cargo test</code> runs it.
              </span>
            </label>
            <label>
              Review checklist (JSON)
              <textarea
                rows={10}
                className="code"
                value={checklist}
                onChange={(e) => setChecklist(e.target.value)}
                placeholder={defaultChecklist}
              />
              <span className="hint">
                Applies to new checklists and to “reset”.{' '}
                {!checklist.trim() && (
                  <button className="link" onClick={() => setChecklist(defaultChecklist)}>
                    Start from the default
                  </button>
                )}
              </span>
            </label>
          </div>
        )}
        <div className="settings-actions">
          <button onClick={onClose}>Cancel</button>
          <button onClick={save} disabled={!loaded || saving}>
            {saving ? 'Saving…' : 'Save'}
          </button>
        </div>
      </div>
    </div>
  )
}
