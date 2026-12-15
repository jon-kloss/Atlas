// The docked arrangement (#128, SDD 18.8): "the same interface code in a
// different arrangement". Rust places three opaque webviews around the map
// rectangle and tells each which region it is (src/shell.ts):
// - `top`: the identity bar, the hover readout (nothing can float over the
//   map here) and, while the inspector is collapsed, the button that brings
//   it back;
// - `rail`: the tool rail and the open tool's panel, and the search box,
//   which opens in the panel's place (#466);
// - `inspector`: the inspector, with the minimap and legend and the status
//   area stacked at its bottom, the code panel's close guard, the first
//   launch screen and the one-time notice.
// Every M1 region component appears in exactly one of them. Each webview has
// its own store and subscription; what two of them must agree on (the
// columns' widths) is Rust's `docked` snapshot field, set with
// `set_docked_sizes`, which also moves the webviews and the map.

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../../api/client";
import { CodeGuard } from "../../code/CodeGuard";
import { OpenInEditorKey } from "../../editor/OpenInEditorKey";
import { IntroHost } from "../../intro/IntroHost";
import { Inspector } from "../../inspector/Inspector";
import { type ShellConfig, reasonText } from "../../shell";
import { useCloseRequest, useDockedSizes, useOpenTool, useRepo, useSearchOpen } from "../../state/selectors";
import { closeTool } from "../../state/store";
import { KeptLine, SearchBox, SearchButton, SearchKey } from "../../search/SearchBox";
import { docked as text } from "../../strings";
import { FirstLaunch } from "../first/FirstLaunch";
import { HoverLine } from "../HoverCard";
import { InspectorFrame } from "../InspectorFrame";
import { createFrameSender, clampWidth } from "../inspectorSize";
import { Legend } from "../legend/Legend";
import { Minimap } from "../minimap/Minimap";
import { OpenToolPanel, RailButtons } from "../rail/ToolRail";
import { IdentityBar, MapCorner, ToolRail } from "../Regions";
import { StatusRegion } from "../status/StatusArea";
import { DOCKED_SPAN, expandForClose, expandWidth, leftWidth } from "./dockedSizes";
import "../layout.css";
import "./docked.css";

function send(sizes: { left?: number; right?: number }) {
  void api.setDockedSizes(sizes).catch((e: unknown) => {
    console.error("atlas: could not set the docked sizes", e);
  });
}

/** The inspector's last open width, from the shared snapshot. */
function useLastOpenWidth(): number | null {
  const { right } = useDockedSizes();
  const last = useRef<number | null>(null);
  if (right > 0) last.current = right;
  return last.current;
}

function subscribeResize(notify: () => void): () => void {
  window.addEventListener("resize", notify);
  return () => window.removeEventListener("resize", notify);
}

/** This webview's width: the column as Rust drew it. */
function useColumnWidth(): number {
  return useSyncExternalStore(subscribeResize, () => window.innerWidth, () => 0);
}

/** The webview for one docked region. */
export function Docked({ config }: { config: ShellConfig }) {
  return (
    <>
      {/* Keys reach only the webview that has the focus: each one listens. */}
      <OpenInEditorKey />
      {config.region === "top" ? (
        <DockedTop />
      ) : config.region === "rail" ? (
        <DockedRail />
      ) : (
        <DockedInspector config={config} />
      )}
    </>
  );
}

function DockedTop() {
  const { right } = useDockedSizes();
  const last = useLastOpenWidth();
  // Collapsing happens in the inspector's webview, so the control that
  // expands it is in this one: when the column closes while this page has
  // been open, focus goes to that control (#587). Not on first load.
  const expand = useRef<HTMLButtonElement>(null);
  const seenRight = useRef(right);
  useEffect(() => {
    if (seenRight.current > 0 && right === 0) expand.current?.focus();
    seenRight.current = right;
  }, [right]);
  return (
    <main className="docked docked-top">
      <IdentityBar />
      {/* What is under the pointer over the map (#131). */}
      <HoverLine />
      {right === 0 && (
        <button
          ref={expand}
          type="button"
          className="docked-expand"
          aria-label={text.expandInspector}
          onClick={() => send({ right: expandWidth(last) })}
        >
          <span aria-hidden="true">‹</span> {text.inspector}
        </button>
      )}
    </main>
  );
}

function DockedRail() {
  const open = useOpenTool();
  // The top bar is too low for a result list: here the search box opens in
  // the rail column, as a tool's panel does (#466).
  const hasRepo = useRepo() != null;
  const searchOpen = useSearchOpen() && hasRepo;
  // An open tool's panel, or the search box, needs a wider left column.
  const toolOpen = open != null || searchOpen;
  useEffect(() => send({ left: leftWidth(toolOpen) }), [toolOpen]);
  return (
    <main className="docked docked-rail">
      {hasRepo && <SearchKey />}
      <ToolRail panel={searchOpen ? <SearchBox docked /> : toolOpen ? <OpenToolPanel /> : undefined} onEscape={searchOpen ? undefined : closeTool}>
        {hasRepo && <SearchButton />}
        <RailButtons />
        {/* The kept set (#521): the legend is in the inspector's webview. */}
        {hasRepo && <KeptLine visible />}
      </ToolRail>
    </main>
  );
}

function DockedInspector({ config }: { config: ShellConfig }) {
  const { right } = useDockedSizes();
  const last = useLastOpenWidth();
  const collapsed = right === 0;
  // Rust may draw the column narrower than asked (a narrow window): drags
  // and key steps start from the width on screen, so they act at once.
  const drawn = useColumnWidth();
  const shown = drawn > 1 ? Math.min(right, drawn) : right;
  // One width a frame at most while the handle is dragged, the last always.
  const sender = useRef<((px: number) => void) | null>(null);
  sender.current ??= createFrameSender<number>(
    (px) => send({ right: px }),
    () => false,
    (run) => requestAnimationFrame(run),
  );
  // The unsaved-edits prompt lives here: a close request opens a collapsed
  // inspector so it can be seen.
  const closeRequest = useCloseRequest();
  const seenClose = useRef(closeRequest);
  useEffect(() => {
    if (expandForClose(seenClose.current, closeRequest, right)) send({ right: expandWidth(last) });
    seenClose.current = closeRequest;
  }, [closeRequest, right, last]);

  return (
    <main className="docked docked-inspector">
      <Notice config={config} />
      <InspectorFrame
        docked
        width={clampWidth(shown, DOCKED_SPAN)}
        windowWidth={DOCKED_SPAN}
        collapsed={collapsed}
        onWidth={(px) => sender.current?.(px)}
        onCollapsed={(c) => send({ right: c ? 0 : expandWidth(last) })}
      >
        <Inspector />
      </InspectorFrame>
      <MapCorner>
        <Minimap />
        <Legend />
      </MapCorner>
      <StatusRegion />
      <FirstLaunch />
      {/* The code panel's events and prompts live with the inspector (#144). */}
      <CodeGuard />
      {/* Introductions for the controls in this column (#368); the other two webviews are too small for a card. */}
      <IntroHost />
    </main>
  );
}

/** The one-time notice (SDD 17.3): docked layout the user did not ask for. */
function Notice({ config }: { config: ShellConfig }) {
  const [open, setOpen] = useState(true);
  if (!config.notice || !open) return null;
  return (
    <div className="notice" role="status">
      <strong>{text.noticeTitle}</strong>
      <p>{text.noticeBody}</p>
      <p className="quiet">{reasonText(config)}</p>
      <button type="button" onClick={() => setOpen(false)}>
        {text.dismiss}
      </button>
    </div>
  );
}
