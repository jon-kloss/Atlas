import React from "react";
import { Button } from "./button";
import * as ui from "./ui";

export function App({ items }) {
  return (
    <div className="app">
      <Button onClick={() => items.push(1)}>Go</Button>
      <ui.Panel>
        <Item />
        <ui.item />
        <lower />
        <svg:path />
      </ui.Panel>
      {items.map(i => <Row key={i} />)}
    </div>
  );
}
