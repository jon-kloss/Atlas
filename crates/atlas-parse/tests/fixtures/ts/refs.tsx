import React from "react";
import { Panel, type Props } from "./panel";

interface Local extends Props {}

export function Card<T>({ item }: { item: T }): JSX.Element {
  const v = item as Local;
  return (
    <Panel<Local> title="x">
      <Inner.Part value={v as Local} />
      <span />
    </Panel>
  );
}
class Page extends React.Component<Props, State> {
  render() {
    return <Card item={this.props} />;
  }
}
