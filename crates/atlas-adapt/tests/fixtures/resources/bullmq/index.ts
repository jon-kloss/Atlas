import { Queue, Worker } from "bullmq";
const jobs = new Queue("events");
jobs.add("created", payload);
new Worker("events", work);
new Worker(name, work);
unrelated.add("events", payload);
