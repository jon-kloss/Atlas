import { Client } from "pg";
const db = new Client();
db.query("DELETE FROM orders");
db.query("INSERT INTO orders(id) VALUES (1)");
db.query(dynamic);
other.query("UPDATE decoy SET id = 2");
