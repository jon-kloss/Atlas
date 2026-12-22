from flask import Flask, Blueprint

app = Flask(__name__)
orders = Blueprint("orders", __name__, url_prefix="/original")
drafts = Blueprint("drafts", __name__)

@app.route("/health")
def health():
    return "ok"

@orders.route("/")
def index():
    return "orders"

@orders.route(
    "/<int:order_id>",
    methods=["POST"],
)
def update(order_id):
    return order_id

@orders.get("/status")
@orders.route("/search", methods=("get", "POST", "POST"))
def lookup():
    return "results"

@drafts.route("/unpublished")
def unpublished():
    return "draft"

app.register_blueprint(orders, url_prefix="/v1/")

client = Other()
client.register_blueprint(drafts)

@client.post("/decoy")
def decoy():
    pass

@app.route("/unknown", methods=allowed)
def unknown():
    pass

@app.route(f"/dynamic/{version}")
def dynamic():
    pass

@app.route("/options", **settings)
def options():
    pass

def factory(app):
    @app.route("/shadowed")
    def hidden():
        pass
