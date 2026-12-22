import { register, send } from "board";
register(GET, "/cards", listCards);
send(GET, "/cards", board);
unregister(GET, "/near-miss", listCards);
resend(GET, "/near-miss", board);
