import React from "react";
import { readFileSync } from "node:fs";
import { add, mul, hello, Widget, cycles } from "@mono/core";
import * as math from "@mono/core/math";
import { isOn } from "@mono/core/feat/flag";
import { missing } from "@mono/core/not-exported";
import Button from "./Button";
import { config, loadConfig } from "~/config";
import { trim } from "utils/strings";
import { nothing } from "@/aliased";
import "./styles.css";
import logo from "./logo.svg";

const legacy = require("./legacy");
const { pad } = require("./legacy");

export class Report {
  loadConfig(): void {
    loadConfig();
  }
}

export function App(): JSX.Element {
  add(1, 2);
  mul(2, 3);
  hello("x");
  Widget.create();
  math.add(1, 1);
  isOn();
  cycles.fromA();
  legacy.pad("a");
  pad("b");
  trim(" c ");
  loadConfig();
  missing();
  nothing();
  readFileSync(logo);
  console.log(config, React);
  return <Button label="x" />;
}
