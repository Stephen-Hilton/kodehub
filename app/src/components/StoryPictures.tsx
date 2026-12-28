// The drawings of the "What is Kodehub?" tab: plain boxes and arrows in the application's colours.
import type { Slide } from "../lib/story";

const C = { person: "#facc15", agent: "#a78bfa", hub: "#8b9bff", ok: "#34d399", run: "#38bdf8", data: "#fb923c", dim: "#8a93a8", text: "#e6e9f2" };

function Box({ x, y, w, h, title, sub, c }: { x: number; y: number; w: number; h: number; title: string; sub?: string[]; c: string }) {
  const lines = sub ?? [];
  const top = y + h / 2 - lines.length * 8 + 5;
  return (
    <g>
      <rect x={x} y={y} width={w} height={h} rx={10} fill="#0f1626" stroke={c} strokeWidth={1.6} />
      <text x={x + w / 2} y={top} textAnchor="middle" fill={C.text} fontSize={15} fontWeight={650}>{title}</text>
      {lines.map((l, i) => <text key={l} x={x + w / 2} y={top + 18 + i * 16} textAnchor="middle" fill={C.dim} fontSize={12}>{l}</text>)}
    </g>
  );
}
function Arrow({ x1, y1, x2, y2, label, both, dashed, lx, ly }: { x1: number; y1: number; x2: number; y2: number; label?: string; both?: boolean; dashed?: boolean; lx?: number; ly?: number }) {
  return (
    <g>
      <line x1={x1} y1={y1} x2={x2} y2={y2} stroke={C.dim} strokeWidth={1.5} markerEnd="url(#story-tip)" markerStart={both ? "url(#story-tip)" : undefined} strokeDasharray={dashed ? "5 4" : undefined} />
      {label && <text x={lx ?? (x1 + x2) / 2} y={ly ?? (y1 + y2) / 2 - 7} textAnchor="middle" fill={C.dim} fontSize={12}>{label}</text>}
    </g>
  );
}
const Frame = ({ x, y, w, h, title, c }: { x: number; y: number; w: number; h: number; title: string; c: string }) => (
  <g><rect x={x} y={y} width={w} height={h} rx={14} fill="rgba(255,255,255,0.02)" stroke={c} strokeWidth={1.4} /><text x={x + 16} y={y + 23} fill={c} fontSize={13} fontWeight={650}>{title}</text></g>
);

const DRAW: Partial<Record<Slide["picture"], { alt: string; h: number; body: () => React.ReactNode }>> = {
  cover: { alt: "People give direction to the hub; agents take work from it and hand in changes; the hub tests changes and deploys releases.", h: 300, body: () => <>
    <Box x={20} y={100} w={190} h={90} title="People" sub={["goals, requirements,", "decisions"]} c={C.person} />
    <Box x={355} y={60} w={250} h={170} title="Kodehub" sub={["one graph: why, what, code,", "tests and history", "", "queue · locks · rules"]} c={C.hub} />
    <Box x={750} y={20} w={190} h={80} title="Agents" sub={["yours, or Kodehub's"]} c={C.agent} />
    <Box x={750} y={195} w={190} h={80} title="Test containers" sub={["no AI inside"]} c={C.run} />
    <Arrow x1={210} y1={145} x2={350} y2={145} label="direction" both />
    <Arrow x1={605} y1={95} x2={745} y2={60} label="work · changes" both lx={672} ly={62} />
    <Arrow x1={605} y1={195} x2={745} y2={235} label="runs · results" both lx={672} ly={238} />
  </> },
  ideas: { alt: "People: goals, judgement, priorities, accountability. Agents: planning, writing, testing, reviewing, operating. Between them, a requirement.", h: 250, body: () => <>
    <Frame x={20} y={20} w={350} h={210} title="People: what does not exist yet" c={C.person} />
    {["What should this do, and for whom?", "What matters more when two goals clash?", "Is this good enough to release?", "Who answers for it?"].map((t, i) => <text key={t} x={40} y={78 + i * 36} fill={C.text} fontSize={14}>{t}</text>)}
    <Box x={410} y={85} w={140} h={80} title="Requirement" sub={["the handover"]} c={C.hub} />
    <Arrow x1={372} y1={125} x2={405} y2={125} /><Arrow x1={552} y1={125} x2={585} y2={125} />
    <Frame x={590} y={20} w={350} h={210} title="Agents: everything already known" c={C.agent} />
    {["Break it down and plan it", "Write the tests, then the code", "Check it, and check it again", "Keep it running, documented and current"].map((t, i) => <text key={t} x={610} y={78 + i * 36} fill={C.text} fontSize={14}>{t}</text>)}
  </> },
  graph: { alt: "A context holds a container, which holds a component, which holds code and a test. A requirement points at the component and the test proves it. A code node has versions 1, 2 and 3.", h: 320, body: () => <>
    <Frame x={250} y={15} w={440} h={290} title="Context: Authentication" c={C.hub} />
    <Frame x={272} y={52} w={396} h={236} title="Container: sign-in service" c={C.run} />
    <Frame x={294} y={90} w={352} h={180} title="Component: passwords" c={C.data} />
    <Box x={315} y={140} w={140} h={60} title="hash_password" sub={["code"]} c={C.agent} />
    <Box x={490} y={140} w={135} h={60} title="hash differs" sub={["test"]} c={C.ok} />
    <Arrow x1={490} y1={170} x2={459} y2={170} />
    <Box x={20} y={135} w={180} h={70} title="Requirement" sub={["passwords are never", "stored as text"]} c={C.person} />
    <Arrow x1={200} y1={170} x2={290} y2={170} label="applies" lx={225} />
    <path d="M110 205 C110 300 557 300 557 204" fill="none" stroke={C.ok} strokeWidth={1.5} strokeDasharray="5 4" markerEnd="url(#story-tip)" />
    <text x={330} y={258} textAnchor="middle" fill={C.ok} fontSize={12}>proven by</text>
    <text x={725} y={95} fill={C.dim} fontSize={12}>versions, never changed</text>
    {[3, 2, 1].map((v, i) => <Box key={v} x={725} y={110 + i * 52} w={190} h={40} title={`hash_password v${v}`} c={i ? "#334155" : C.agent} />)}
  </> },
  together: { alt: "Agent A holds a lock on a node. Agent B wants the same node; the hub settles who goes first before B starts.", h: 250, body: () => <>
    <Box x={20} y={30} w={190} h={70} title="Agent A" sub={["changing sign-in"]} c={C.agent} />
    <Box x={20} y={150} w={190} h={70} title="Agent B" sub={["wants sign-in too"]} c={C.agent} />
    <Box x={380} y={25} w={200} h={80} title="sign-in" sub={["locked by A, lease 90 s"]} c={C.data} />
    <Box x={380} y={145} w={200} h={80} title="The hub decides" sub={["before B starts"]} c={C.hub} />
    <Arrow x1={210} y1={65} x2={375} y2={65} label="holds" /><Arrow x1={210} y1={185} x2={375} y2={185} label="says what it will change" />
    <Arrow x1={480} y1={105} x2={480} y2={140} dashed />
    {["A goes first, then B", "A takes on B's change as well", "both go on, and are merged"].map((t, i) => <g key={t}><Arrow x1={580} y1={185} x2={690} y2={135 + i * 48} /><text x={702} y={140 + i * 48} fill={C.text} fontSize={14}>{t}</text></g>)}
  </> },
  trust: { alt: "A change passes tests, blind review, a check for orphan code and a check of requirements. Only then is it accepted; otherwise it goes back.", h: 230, body: () => <>
    <Box x={10} y={55} w={130} h={64} title="Change" sub={["from an agent"]} c={C.agent} />
    {[["Tests pass", "every one affected"], ["Blind review", "by another agent"], ["No orphans", "all code has a reason"]].map(([t, u], i) => <g key={t}><Arrow x1={140 + i * 197} y1={87} x2={176 + i * 197} y2={87} /><Box x={181 + i * 197} y={50} w={155} h={74} title={t} sub={[u]} c={C.run} /></g>)}
    <Arrow x1={731} y1={87} x2={795} y2={87} label="all" /><Box x={800} y={55} w={145} h={64} title="Accepted" sub={["the whole change"]} c={C.ok} />
    <path d="M457 126 C457 210 75 210 75 124" fill="none" stroke="#f87171" strokeWidth={1.5} strokeDasharray="5 4" markerEnd="url(#story-tip)" />
    <text x={270} y={208} textAnchor="middle" fill="#f87171" fontSize={12}>anything fails: back, with the reason</text>
  </> },
  runs: { alt: "Local: hub, agents, tests and models are all yours. Hosted: Kodehub runs the hub; tests, builds and agents are yours or Kodehub's, as you choose.", h: 290, body: () => <>
    <Frame x={20} y={15} w={400} h={260} title="Local: all of it on your machines" c={C.ok} />
    <Box x={45} y={60} w={350} h={60} title="Hub" sub={["graph, queue, releases"]} c={C.hub} />
    <Box x={45} y={135} w={165} h={55} title="Your agents" c={C.agent} /><Box x={230} y={135} w={165} h={55} title="Tests and builds" c={C.run} />
    <Box x={45} y={205} w={350} h={50} title="Your model logins" c={C.person} />
    <Frame x={500} y={15} w={440} h={260} title="Hosted: Kodehub runs the hub" c={C.hub} />
    <Box x={525} y={60} w={390} h={60} title="Hub" sub={["run and backed up by Kodehub"]} c={C.hub} />
    <Box x={525} y={135} w={185} h={55} title="Agents" sub={["yours or Kodehub's"]} c={C.agent} /><Box x={730} y={135} w={185} h={55} title="Tests and builds" sub={["yours or Kodehub's"]} c={C.run} />
    <Box x={525} y={205} w={390} h={50} title="Models" sub={["you choose which, and who holds the login"]} c={C.person} />
  </> },
  release: { alt: "Releases 1.3.0, 1.4.0 and 1.5.0 on one side; environments Dev, Test and Prod on the other. 1.5.0 is deployed to Dev, 1.4.0 to Test and 1.3.0 to Prod.", h: 260, body: () => <>
    <Frame x={20} y={15} w={330} h={230} title="Releases: what" c={C.hub} /><Frame x={610} y={15} w={330} h={230} title="Environments: where" c={C.ok} />
    {[["1.5.0", "open: work goes in"], ["1.4.0", "frozen"], ["1.3.0", "frozen"]].map(([t, u], i) => <Box key={t} x={60} y={50 + i * 63} w={250} h={52} title={t} sub={[u]} c={i ? "#64748b" : C.hub} />)}
    {["Dev", "Test", "Prod"].map((t, i) => <Box key={t} x={650} y={50 + i * 63} w={250} h={52} title={t} c={C.ok} />)}
    {[0, 1, 2].map((i) => <Arrow key={i} x1={312} y1={76 + i * 63} x2={645} y2={76 + i * 63} label="deployed to" />)}
  </> },
};

export function StoryPicture({ name }: { name: Slide["picture"] }) {
  const d = DRAW[name];
  if (!d) return null;
  return (
    <svg className="story-picture" viewBox={`0 0 960 ${d.h}`} role="img" aria-label={d.alt} data-testid={`story-picture-${name}`}>
      <defs><marker id="story-tip" viewBox="0 0 10 10" refX={9} refY={5} markerWidth={7} markerHeight={7} orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill={C.dim} /></marker></defs>
      {d.body()}
    </svg>
  );
}
