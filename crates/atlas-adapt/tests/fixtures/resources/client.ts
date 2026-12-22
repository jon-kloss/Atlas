import { Pool } from "pg";
import { Queue, Worker as Consumer } from "bullmq";
import { connect } from "mqtt";
import config from "config";

const db = new Pool({ connectionString: process.env.DATABASE_URL });
const jobs = new Queue("orders");
const bus = connect(process.env["BROKER_URL"]);
const limit = config.get("orders.limit");

export function save(order: Order) {
  db.query("INSERT INTO sales.orders VALUES ($1)", [order.id]);
  jobs.add("process", order);
  bus.publish("orders", order.id);
}
new Consumer("orders", handle);
bus.subscribe("orders");
db.query("SELECT * FROM sales.orders WHERE id = $1", [id]);
