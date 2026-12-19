import { register, send } from "board";
register(GET, "/cards", listCards);
send(GET, "/cards", board);
