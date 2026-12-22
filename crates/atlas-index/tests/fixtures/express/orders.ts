import express from "express";
import { validate } from "./validation";
import { persist } from "./storage";

const app = express();

function createOrder(req, res) {
  const order = validate(req.body);
  const saved = persist(order);
  res.json(saved);
}

app.post("/orders", createOrder);
app.post("/v1/orders", createOrder);

const decoy = { post(path, handler) {} };
decoy.post("/decoy", createOrder);
const dynamicPath = "/unproven";
app.post(dynamicPath, createOrder);
app.post("/middleware", validate, createOrder);
