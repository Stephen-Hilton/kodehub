// The project's embedding model (D-184): what template search uses to compare ideas. The local
// model runs inside Kodehub; another one is any OpenAI-compatible embeddings endpoint, with its
// key kept under Credentials as provider "embedding".
import { useEffect, useState } from "react";
import type { Json } from "../lib/api";

interface Emb { provider?: string; base_url?: string; model?: string; dimensions?: number }

export function EmbeddingSection({ v, editable, onSave, onClear }: { v: Json; editable: boolean; onSave: (v: Json) => void; onClear: () => void }) {
  const cur = (v ?? { provider: "local" }) as Emb;
  const [e, setE] = useState<Emb>(cur);
  useEffect(() => setE((v ?? { provider: "local" }) as Emb), [v]);
  const other = e.provider === "openai_compatible";
  const ok = !other || (!!e.base_url?.match(/^https?:\/\//) && !!e.model?.trim() && (e.dimensions ?? 0) > 0);
  const changed = JSON.stringify(e) !== JSON.stringify(cur);
  return (
    <div data-testid="settings-embedding">
      <div className="cascade-label" style={{ marginTop: 10 }}>Embedding</div>
      <div className="faint" style={{ fontSize: 12.5, marginBottom: 6 }}>
        The model template search uses to find templates by idea, not only by their words. Default: Kodehub's own small model
        (nomic-embed-text v1.5, 768 dimensions), which runs inside Kodehub and sends nothing out. Choose another one when it serves
        your languages or code better; its key goes under Credentials as provider <code>embedding</code>.
      </div>
      <select className="select" disabled={!editable} value={e.provider ?? "local"} data-testid="embedding-provider"
        onChange={(x) => setE(x.target.value === "local" ? { provider: "local" } : { provider: "openai_compatible", base_url: "", model: "", dimensions: 768 })}>
        <option value="local">Kodehub's local model</option>
        <option value="openai_compatible">Another model (OpenAI-compatible endpoint)</option>
      </select>
      {other && (
        <div className="col" style={{ gap: 6, marginTop: 6 }}>
          <input className="input" disabled={!editable} placeholder="https://… (the address before /v1/embeddings)" value={e.base_url ?? ""} onChange={(x) => setE({ ...e, base_url: x.target.value })} data-testid="embedding-url" />
          <input className="input" disabled={!editable} placeholder="Model name" value={e.model ?? ""} onChange={(x) => setE({ ...e, model: x.target.value })} data-testid="embedding-model" />
          <input className="input" disabled={!editable} type="number" min={1} placeholder="Dimensions" value={e.dimensions ?? ""} onChange={(x) => setE({ ...e, dimensions: Number(x.target.value) })} data-testid="embedding-dims" />
        </div>
      )}
      {editable && (
        <div className="row" style={{ gap: 6, marginTop: 6, justifyContent: "flex-end" }}>
          {cur.provider !== "local" && <button className="btn sm" onClick={onClear}>Use the local model</button>}
          <button className="btn sm primary" disabled={!changed || !ok} onClick={() => onSave(e as Json)} data-testid="embedding-save">Save</button>
        </div>
      )}
    </div>
  );
}
