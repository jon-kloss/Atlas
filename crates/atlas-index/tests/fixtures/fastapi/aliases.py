import fastapi as api

app = api.FastAPI()
child = api.APIRouter()
parent = api.APIRouter(prefix="/admin")
app.state.db = db
@child.patch(
    "/settings",
)
@app.put("/settings")
def change_settings():
    pass
settings["debug"] = True
parent.include_router(router=child, prefix="/local")
app.include_router(parent)
app.include_router(child, prefix="/direct")

@child.get("/too-late")
def not_included():
    pass
