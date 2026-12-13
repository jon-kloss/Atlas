export default class Widget {
  static create(): Widget {
    return new Widget();
  }
  render(): void {}
}

export function create(): void {}
