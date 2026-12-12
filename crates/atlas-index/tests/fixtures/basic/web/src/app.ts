export interface Props {
  title: string;
}

export function render(p: Props): string {
  return `<h1>${p.title}</h1>`;
}

class Counter {
  count = 0;
  increment(): number {
    return ++this.count;
  }
}

export default Counter;
