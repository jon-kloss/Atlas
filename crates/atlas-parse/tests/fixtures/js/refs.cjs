const fs = require("fs");
const { readFile, join: pathJoin, ...rest } = require('./io');
const { a = 1, b: { nested }, c: renamed } = require("./destructured");
var old = require("./old").member;
let lazy;
const web = require(`./tmpl`);
require("./bare");
module.exports = { fs, run };
exports.helper = require("./helper");
const dyn = require(name);
const dyn2 = require(`./x${y}`);
const dyn3 = require("a" + "b");

function run(arg) {
  const inner = require("./inner");
  readFile(arg).then(x => inner.go(x));
  fs.readFileSync(arg);
  return new Runner(arg).start();
}
class Runner extends require("./base").Base {}
