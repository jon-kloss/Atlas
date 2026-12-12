import { expect, test } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { useCamera, useSelection } from "./selectors";
import { connect, createAtlasStore, type AtlasStore } from "./store";
import { createApi } from "../api/client";
import type { Envelope } from "../api/bindings";
import { createMockBackend } from "../api/mock/index";

// A stand-in for the inspector: reads only the selection and counts renders.
function Inspector({ store }: { store: AtlasStore }) {
  const renders = useRef(0);
  renders.current += 1;
  const selection = useSelection(store);
  return (
    <p data-testid="inspector">
      {selection?.name ?? "nothing"} / renders {renders.current}
    </p>
  );
}

function Minimap({ store }: { store: AtlasStore }) {
  const camera = useCamera(store);
  return <p data-testid="minimap">heading {camera.heading}</p>;
}

test("the inspector re-renders on selectionChanged and not on cameraChanged", async () => {
  // A backend whose events the test sends by hand.
  let send: (e: Envelope) => void = () => {};
  const backend = createMockBackend("small", (run) => run());
  const api = createApi({
    ...backend,
    async subscribe(cb) {
      send = cb;
      return { ...(await backend.getSnapshot()), seq: 100 };
    },
  });
  const store = createAtlasStore();
  await connect(api, store);
  render(
    <>
      <Inspector store={store} />
      <Minimap store={store} />
    </>,
  );
  const inspector = () => screen.getByTestId("inspector").textContent;
  expect(inspector()).toBe("nothing / renders 1");

  act(() => {
    for (let i = 1; i <= 30; i++) {
      send({ seq: 100 + i, event: { type: "cameraChanged", camera: { centre: [i, 0], heading: i, tilt: 0, frame: [[0, 0], [0, 0], [0, 0], [0, 0]] } } });
    }
  });
  expect(screen.getByTestId("minimap").textContent).toBe("heading 30");
  expect(inspector()).toBe("nothing / renders 1");

  act(() => {
    send({
      seq: 200,
      event: {
        type: "selectionChanged",
        selection: { id: "0000000000000001", kind: "file", name: "main.rs", path: "src/main.rs" },
      },
    });
  });
  expect(inspector()).toBe("main.rs / renders 2");

  // A duplicate changes nothing and renders nothing.
  act(() => {
    send({ seq: 200, event: { type: "selectionChanged", selection: null } });
  });
  expect(inspector()).toBe("main.rs / renders 2");
});
