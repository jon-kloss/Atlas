import React from "react";

export const App = ({ title }: { title: string }) => <div className="a">{title}</div>;

export function Panel(props: { children: React.ReactNode }) {
  const render = () => <span />;
  return <section>{props.children}{render()}</section>;
}

class Legacy extends React.Component<{}> {
  render() {
    return <p />;
  }
}

export default App;
