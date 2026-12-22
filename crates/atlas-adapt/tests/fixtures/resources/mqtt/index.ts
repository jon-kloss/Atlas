import { connect as open } from "mqtt";
const bus = open(options);
bus.publish("sales/events", payload);
bus.subscribe("sales/events");
bus.subscribe(dynamic);
other.publish("decoy", payload);
