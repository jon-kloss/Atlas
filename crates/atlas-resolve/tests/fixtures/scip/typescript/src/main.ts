import { total, makeId, unit } from "./util";
import * as shapes from "./shape";

const c: shapes.Shape = new shapes.Circle(2);
console.log(makeId(1), total([c, unit]));
